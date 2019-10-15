// Copied by rs-lazarus from its std/tools/wasm/frontend.ts into the Old School RuneScape (rev 185)
// client (built 2019-10-15), decompiled to TypeScript on 2026-12-28. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The WasmGC build's front end: reads a client lazarus generated (with Java's primitive types) and
// writes it as lazarus IR (JSON) for crates/lazarus-wasm, plus the runtime members it uses
// (`externals`), which glue.ts turns into the module's imports.
//
//   bun std/tools/wasm/frontend.ts <project dir> <out.json>
//
// The TypeScript is the source: a hand edit reaches the wasm build. Classes, members, overloads
// and runtime declarations come from the type checker. Numbers are typed here, from the Java type
// aliases (`int`, `float`, `long`, ...) and lazarus's idioms (`| 0`, `Math.imul`, `Math.fround`,
// `BigInt.asIntN`), because the checker only sees `number`.

import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, normalize, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript6';

// ---------------------------------------------------------------- types

/** A value's Java-level type. `U` is an int from `>>>` (uint32 in JS). */
export type JT =
    | { k: 'I' }
    | { k: 'U' }
    | { k: 'Z' }
    | { k: 'F' }
    | { k: 'D' }
    | { k: 'J' }
    | { k: 'S' }
    | { k: 'R'; c: string }
    | { k: 'A'; e: Elem }
    | { k: 'N' }
    | { k: 'V' }
    | { k: 'O' };
export type Elem = 'Boolean' | 'Byte' | 'Short' | 'Char' | 'Int' | 'Long' | 'Float' | 'Double' | { Ref: string } | { Array: Elem };

const T = {
    I: { k: 'I' } as JT,
    U: { k: 'U' } as JT,
    Z: { k: 'Z' } as JT,
    F: { k: 'F' } as JT,
    D: { k: 'D' } as JT,
    J: { k: 'J' } as JT,
    S: { k: 'S' } as JT,
    N: { k: 'N' } as JT,
    V: { k: 'V' } as JT,
    O: { k: 'O' } as JT,
};
const intLike = (t: JT) => t.k === 'I' || t.k === 'U' || t.k === 'Z';
const isRef = (t: JT) => t.k === 'R' || t.k === 'A' || t.k === 'S' || t.k === 'O' || t.k === 'N';

const TYPED_ARRAYS: Record<string, Elem> = {
    Int32Array: 'Int',
    Int8Array: 'Byte',
    Int16Array: 'Short',
    Uint16Array: 'Char',
    Uint8Array: 'Boolean',
    Float32Array: 'Float',
    Float64Array: 'Double',
    BigInt64Array: 'Long',
};
const JAVA_ALIASES: Record<string, JT> = {
    int: T.I,
    short: T.I,
    byte: T.I,
    char: T.I,
    float: T.F,
    double: T.D,
    long: T.J,
};

function elemOf(t: JT): Elem {
    switch (t.k) {
        case 'I':
        case 'U':
            return 'Int';
        case 'Z':
            return 'Boolean';
        case 'F':
            return 'Float';
        case 'D':
            return 'Double';
        case 'J':
            return 'Long';
        case 'S':
            return { Ref: 'java/lang/String' };
        case 'R':
            return { Ref: t.c };
        case 'A':
            return { Array: t.e };
        default:
            return { Ref: 'java/lang/Object' };
    }
}

function jtOfElem(e: Elem): JT {
    if (typeof e === 'string') {
        switch (e) {
            case 'Boolean':
            case 'Byte':
            case 'Short':
            case 'Char':
            case 'Int':
                return T.I;
            case 'Long':
                return T.J;
            case 'Float':
                return T.F;
            case 'Double':
                return T.D;
        }
    }
    if ('Ref' in e) return e.Ref === 'java/lang/String' ? T.S : e.Ref === 'java/lang/Object' ? T.O : { k: 'R', c: e.Ref };
    return { k: 'A', e: e.Array };
}

function elemDesc(e: Elem): string {
    if (typeof e === 'string') return { Boolean: 'Z', Byte: 'B', Short: 'S', Char: 'C', Int: 'I', Long: 'J', Float: 'F', Double: 'D' }[e];
    if ('Ref' in e) return `L${e.Ref};`;
    return '[' + elemDesc(e.Array);
}

function desc(t: JT): string {
    switch (t.k) {
        case 'I':
        case 'U':
            return 'I';
        case 'Z':
            return 'Z';
        case 'F':
            return 'F';
        case 'D':
            return 'D';
        case 'J':
            return 'J';
        case 'V':
            return 'V';
        case 'S':
            return 'Ljava/lang/String;';
        case 'R':
            return `L${t.c};`;
        case 'A':
            return '[' + elemDesc(t.e);
        default:
            return 'Ljava/lang/Object;';
    }
}

function irType(t: JT): unknown {
    switch (t.k) {
        case 'I':
        case 'U':
        case 'Z':
            return 'Int';
        case 'F':
            return 'Float';
        case 'D':
            return 'Double';
        case 'J':
            return 'Long';
        case 'V':
            return 'Void';
        case 'N':
            return 'Null';
        case 'S':
            return { Ref: 'java/lang/String' };
        case 'R':
            return { Ref: t.c };
        case 'A':
            return { Array: t.e };
        default:
            return { Ref: 'java/lang/Object' };
    }
}

function fieldType(t: JT): unknown {
    switch (t.k) {
        case 'I':
        case 'U':
            return { Base: 'Int' };
        case 'Z':
            return { Base: 'Boolean' };
        case 'F':
            return { Base: 'Float' };
        case 'D':
            return { Base: 'Double' };
        case 'J':
            return { Base: 'Long' };
        case 'A': {
            const inner = (e: Elem): unknown => {
                if (typeof e === 'string') return { Base: e };
                if ('Ref' in e) return { Object: e.Ref };
                return { Array: inner(e.Array) };
            };
            return { Array: inner(t.e) };
        }
        case 'S':
            return { Object: 'java/lang/String' };
        case 'R':
            return { Object: t.c };
        default:
            return { Object: 'java/lang/Object' };
    }
}

function bucket(t: JT): string {
    switch (t.k) {
        case 'I':
        case 'U':
        case 'Z':
            return 'Int';
        case 'F':
            return 'Float';
        case 'D':
            return 'Double';
        case 'J':
            return 'Long';
        default:
            return 'Ref';
    }
}

// ---------------------------------------------------------------- output model

interface OutField {
    name: string;
    descriptor: string;
    access: number;
    constant: null;
    mapped: null;
}
interface OutMethod {
    name: string;
    descriptor: string;
    access: number;
    mapped: string | null;
    params: unknown[];
    locals: unknown[];
    stack_regs: unknown[];
    body: unknown[] | null;
    optimized: boolean;
}
interface OutClass {
    name: string;
    mapped: string | null;
    super: string | null;
    interfaces: string[];
    access: number;
    fields: OutField[];
    methods: OutMethod[];
}

/** A runtime member the client uses; glue.ts builds the import for each. */
export interface External {
    key: string;
    kind: 'static' | 'virtual' | 'new' | 'getstatic' | 'putstatic' | 'getfield' | 'putfield' | 'instanceof' | 'cast' | 'super' | 'spawn' | 'jni' | 'jnistatic';
    module: string; // std module path (no extension), or '' for JS globals
    symbol: string; // exported name in that module
    member: string; // member name, or '' for the symbol itself
    params: string[]; // parameter descriptors
    ret: string; // return descriptor
    await: boolean; // the client awaits it: a suspending import
}

const ACC_PRIVATE = 0x2;
const ACC_STATIC = 0x8;
const ACC_ABSTRACT = 0x400;
const ACC_INTERFACE = 0x200;

// ---------------------------------------------------------------- program

// absolute: the virtual runtime files (src/$wasm/...) must have the paths the compiler resolves imports to
const projectDir = process.argv[2] ? resolve(process.argv[2]) : '';
const outPath = process.argv[3];
if (!projectDir || !outPath) {
    console.error('usage: bun frontend.ts <project dir> <out.json>');
    process.exit(2);
}
const cfg = ts.readConfigFile(join(projectDir, 'tsconfig.json'), ts.sys.readFile);
const parsed = ts.parseJsonConfigFileContent(cfg.config, ts.sys, projectDir);
const srcDir = join(projectDir, 'src');

// Runtime classes the module carries itself (tools/wasm/runtime/<std path>.ts): compiled as client
// code at src/$wasm/<std path>.ts, a file the program sees though none is written, and taking the
// place of the std class at that path (see classIdOf).
const runtimeDir = join(dirname(fileURLToPath(import.meta.url)), 'runtime');
const runtimeFiles = new Map<string, string>(); // virtual path -> source
const shadowedStd = new Map<string, string>(); // std class id -> the module's class id
(function collect(dir: string, rel: string) {
    if (!existsSync(dir)) return;
    for (const ent of readdirSync(dir, { withFileTypes: true })) {
        if (ent.isDirectory()) collect(join(dir, ent.name), `${rel}${ent.name}/`);
        else if (ent.name.endsWith('.ts')) {
            const path = `${rel}${ent.name.slice(0, -3)}`;
            // a support file ($native.ts): compiled, standing in for nothing
            if (ent.name.startsWith('$')) {
                runtimeFiles.set(join(srcDir, '$wasm', `${path}.ts`), readFileSync(join(dir, ent.name), 'utf8'));
                continue;
            }
            // only where the project's std has the class it replaces
            if (!existsSync(join(srcDir, 'std', `${path}.ts`))) continue;
            runtimeFiles.set(join(srcDir, '$wasm', `${path}.ts`), readFileSync(join(dir, ent.name), 'utf8'));
            const name = path.split('/').pop()!;
            shadowedStd.set(`${path}#${name}`, `$wasm/${path}`);
        }
    }
})(runtimeDir, '');
const host = ts.createCompilerHost(parsed.options);
const baseGetSourceFile = host.getSourceFile.bind(host);
const baseFileExists = host.fileExists.bind(host);
const baseReadFile = host.readFile.bind(host);
const virtualPath = (f: string) => normalize(f);
// the virtual files' directories (module resolution looks for the directory before the file)
const virtualDirs = new Set<string>();
for (const f of runtimeFiles.keys()) for (let d = dirname(f); d.length > srcDir.length; d = dirname(d)) virtualDirs.add(d);
const baseDirectoryExists = host.directoryExists?.bind(host);
host.directoryExists = (d) => virtualDirs.has(virtualPath(d)) || (baseDirectoryExists ? baseDirectoryExists(d) : ts.sys.directoryExists(d));
host.fileExists = (f) => runtimeFiles.has(virtualPath(f)) || baseFileExists(f);
host.readFile = (f) => runtimeFiles.get(virtualPath(f)) ?? baseReadFile(f);
host.getSourceFile = (f, lang, onError, create) => {
    const text = runtimeFiles.get(virtualPath(f));
    return text !== undefined ? ts.createSourceFile(f, text, lang) : baseGetSourceFile(f, lang, onError, create);
};
const program = ts.createProgram([...parsed.fileNames, ...runtimeFiles.keys()], parsed.options, host);
const checker = program.getTypeChecker();
// the module's runtime classes must type-check in this project (they compile against its std)
for (const f of runtimeFiles.keys()) {
    const sf = program.getSourceFile(f);
    const diags = sf ? ts.getPreEmitDiagnostics(program, sf) : [];
    if (diags.length) {
        for (const d of diags) console.error(`${f}: ${ts.flattenDiagnosticMessageText(d.messageText, '\n')}`);
        throw new Error(`tools/wasm/runtime does not type-check in ${projectDir}`);
    }
}

function relModule(file: string): string {
    return relative(srcDir, file).split(sep).join('/').replace(/\.ts$/, '');
}
function isStdFile(file: string): boolean {
    return relModule(file).startsWith('std/');
}
/** `x` names the runtime (std) class `name`, e.g. java.util.Arrays. */
/** `x` names std's class `name` (under that name, or imported as another: `Arrays as UtilArrays`). */
function isStdClassRef(x: ts.Expression, name: string): boolean {
    if (!ts.isIdentifier(x)) return false;
    const decl = resolveSymbol(x)?.declarations?.[0];
    if (!decl || !(ts.isClassDeclaration(decl) || ts.isVariableDeclaration(decl)) || (decl.name as ts.Identifier | undefined)?.getText() !== name) return false;
    return isStdFile(decl.getSourceFile().fileName);
}
function isClientFile(file: string): boolean {
    const rel = relModule(file);
    return !rel.startsWith('..') && !rel.startsWith('std/') && !['boot', 'index', '$internal', 'wasm-entry', 'wasm-boot', 'wasm-rt', 'wasm-mirrors'].includes(rel) && !file.endsWith('.d.ts');
}

const warnings = new Map<string, number>();
const warnedAt = new Map<string, string>();
let currentLoc = '';
function warn(msg: string) {
    warnings.set(msg, (warnings.get(msg) ?? 0) + 1);
    if (!warnedAt.has(msg)) warnedAt.set(msg, currentLoc);
}
function noteLocation(n: ts.Node) {
    if (n.pos < 0) return;
    const sf = n.getSourceFile();
    if (!sf) return;
    currentLoc = `${relModule(sf.fileName)}.ts:${sf.getLineAndCharacterOfPosition(n.getStart()).line + 1}`;
}

function resolveSymbol(node: ts.Node): ts.Symbol | undefined {
    let sym = checker.getSymbolAtLocation(node);
    if (sym && sym.flags & ts.SymbolFlags.Alias) sym = checker.getAliasedSymbol(sym);
    return sym;
}

/** A class's id: its module path for client classes; `<std module>#<name>` for runtime ones. */
function classIdOf(decl: ts.Declaration): string {
    const sf = decl.getSourceFile();
    const rel = relModule(sf.fileName);
    const name = (decl as ts.ClassDeclaration).name?.text ?? 'default';
    if (rel.startsWith('std/')) {
        // a runtime class the module carries itself: its own (tools/wasm/runtime)
        const id = `${rel.slice(4)}#${name}`;
        return shadowedStd.get(id) ?? id;
    }
    if (sf.fileName.includes('node_modules') || sf.isDeclarationFile) return `$lib#${name}`;
    const base = rel.split('/').pop();
    return base === name ? rel : `${rel}#${name}`;
}

/** The client's modules the WasmGC build runs as JavaScript. */
const JS_SIDE = ['boot', '$jni', '$reflection', '$classpath'];
const clientClasses = new Map<string, ts.ClassDeclaration>();
/** The client's Java interfaces (`export interface X` with its `interfaceToken`). */
const clientInterfaces = new Map<string, ts.InterfaceDeclaration>();
/**
 * An interface's static members (its fields, static methods and initializer: bouncycastle's object
 * identifier interfaces), in the class the decompiler gives it beside the interface
 * (`export const X = class X { static ... }`), lowered into the interface.
 */
const interfaceStatics = new Map<string, ts.ClassExpression>();
/**
 * A class's static initializer that runs once the class exists: a block at module level after it
 * (the decompiler's `after_class`, for one whose code reads the class's own statics through another
 * class). The rest of the class's static initializer, after its field initializers.
 */
const afterClass = new Map<string, ts.Block[]>();
for (const sf of program.getSourceFiles()) {
    if (!isClientFile(sf.fileName)) continue;
    let last: string | null = null;
    for (const st of sf.statements) {
        if (ts.isClassDeclaration(st) && st.name) clientClasses.set((last = classIdOf(st)), st);
        else if (ts.isInterfaceDeclaration(st)) clientInterfaces.set(classIdOf(st), st);
        else if (ts.isVariableStatement(st)) {
            for (const d of st.declarationList.declarations) {
                if (d.initializer && ts.isClassExpression(d.initializer) && d.initializer.name) interfaceStatics.set((last = classIdOf(d.initializer)), d.initializer);
            }
        } else if (ts.isBlock(st) && last !== null) {
            const blocks = afterClass.get(last);
            if (blocks) blocks.push(st);
            else afterClass.set(last, [st]);
        } else if (!JS_SIDE.includes(relModule(sf.fileName)) && !ts.isImportDeclaration(st) && !ts.isExportDeclaration(st) && !ts.isExportAssignment(st) && !ts.isTypeAliasDeclaration(st) && !ts.isFunctionDeclaration(st) && !ts.isEnumDeclaration(st) && !ts.isEmptyStatement(st)) {
            // what the TypeScript build runs when it loads the module, and this one would not
            noteLocation(st);
            warn(`module-level ${ts.SyntaxKind[st.kind]}`);
        }
    }
}
for (const id of [...interfaceStatics.keys()]) if (!clientInterfaces.has(id)) interfaceStatics.delete(id);
/**
 * A member of an interface's statics class that only serves TypeScript's instanceof (its
 * `interfaceName` and `[Symbol.hasInstance]`): the module tests interfaces itself.
 */
function interfaceTokenMember(mem: ts.ClassElement): boolean {
    return ts.isPropertyDeclaration(mem) && (ts.isComputedPropertyName(mem.name) || (ts.isIdentifier(mem.name) && mem.name.text === 'interfaceName'));
}
/** A class or interface the module compiles (not a runtime one). */
const isClientType = (id: string) => clientClasses.has(id) || clientInterfaces.has(id);

/**
 * `$fin` state bags: per class, the fields a finalizer tracker holds (`{ name: type }`). As in the
 * TypeScript build, they live in a struct of their own (class `<class>$fin`, the object's `$fin`
 * field): the glue keeps the bag when the object is collected and `$fin.run` calls `finalize()` on
 * a stand-in of the class that has it (ObjectOps.trackFinalizerStandIn's stand-in).
 */
function finFields(cls: ts.ClassLikeDeclaration): Map<string, ts.TypeNode | undefined> | null {
    for (const mem of cls.members) {
        if (ts.isPropertyDeclaration(mem) && ts.isIdentifier(mem.name) && mem.name.text === '$fin' && mem.type && ts.isTypeLiteralNode(mem.type)) {
            const out = new Map<string, ts.TypeNode | undefined>();
            for (const m of mem.type.members) if (ts.isPropertySignature(m) && ts.isIdentifier(m.name)) out.set(m.name.text, m.type);
            return out;
        }
    }
    return null;
}
const finBagId = (cls: string) => cls + '$fin';
const finBagJT = (cls: string): JT => ({ k: 'R', c: finBagId(cls) });
/** The classes with finalizers, numbered in this order for `$fin.run`. */
const finClasses: string[] = [];
function finIndex(cls: string): number {
    let i = finClasses.indexOf(cls);
    if (i < 0) i = finClasses.push(cls) - 1;
    return i;
}
/** `obj.$fin`: the bag of `cls` (or a subclass) `obj`. */
const finBagOf = (cls: string, obj: unknown) => ({ GetField: { field: memberRef(cls, '$fin', desc(finBagJT(cls))), receiver: obj, ty: irType(finBagJT(cls)) } });
/** A field's receiver: the object, or the object's bag for a `$fin` field. */
const fieldRecv = (f: FieldInfo, recv: unknown) => (f.bag ? finBagOf(f.bag, recv) : recv);
/** A field the module lays out: a client class's, or a `$fin` field in its bag. */
const ownField = (f: FieldInfo) => clientClasses.has(f.owner) || interfaceStatics.has(f.owner) || f.bag !== undefined;
/** Synthetic methods made while lowering a class (deferred native initializers), added to it after. */
let syntheticMethods: OutMethod[] = [];
let syntheticCount = 0;

function classDeclOfSymbol(sym: ts.Symbol | undefined): ts.ClassLikeDeclaration | ts.InterfaceDeclaration | undefined {
    const d = sym?.declarations?.find((d) => ts.isClassDeclaration(d) || ts.isInterfaceDeclaration(d));
    return d as ts.ClassLikeDeclaration | ts.InterfaceDeclaration | undefined;
}

// ---------------------------------------------------------------- type nodes

function jtOfTypeNode(t: ts.TypeNode | undefined): JT | null {
    if (!t) return null;
    // a type guard's result (`v is T`: Array.isArray, the interface tokens) is a boolean; an
    // assertion (`asserts v is T`) returns nothing
    if (ts.isTypePredicateNode(t)) return t.assertsModifier ? T.V : T.Z;
    switch (t.kind) {
        case ts.SyntaxKind.NumberKeyword:
            return T.D;
        case ts.SyntaxKind.BigIntKeyword:
            return T.J;
        case ts.SyntaxKind.BooleanKeyword:
            return T.Z;
        case ts.SyntaxKind.StringKeyword:
            return T.S;
        case ts.SyntaxKind.VoidKeyword:
        case ts.SyntaxKind.UndefinedKeyword:
            return T.V;
        case ts.SyntaxKind.UnknownKeyword:
        case ts.SyntaxKind.AnyKeyword:
        case ts.SyntaxKind.ObjectKeyword:
            return T.O;
    }
    if (ts.isParenthesizedTypeNode(t)) return jtOfTypeNode(t.type);
    if (ts.isLiteralTypeNode(t)) return t.literal.kind === ts.SyntaxKind.NullKeyword ? T.N : T.O;
    if (ts.isUnionTypeNode(t)) {
        const parts = t.types.map(jtOfTypeNode).filter((x): x is JT => !!x && x.k !== 'N' && x.k !== 'V');
        if (parts.length === 1) return parts[0];
        // `T | Promise<T>`
        if (parts.length > 1 && parts.every((p) => JSON.stringify(p) === JSON.stringify(parts[0]))) return parts[0];
        if (parts.length === 0 && t.types.some((x) => jtOfTypeNode(x)?.k === 'V')) return T.V;
        return T.O;
    }
    if (ts.isArrayTypeNode(t)) return { k: 'A', e: elemOf(jtOfTypeNode(t.elementType) ?? T.O) };
    if (ts.isTypeReferenceNode(t)) {
        const name = t.typeName.getText();
        if (JAVA_ALIASES[name]) return JAVA_ALIASES[name];
        if (TYPED_ARRAYS[name]) return { k: 'A', e: TYPED_ARRAYS[name] };
        if (name === 'Array' || name === 'ReadonlyArray') return { k: 'A', e: elemOf(jtOfTypeNode(t.typeArguments?.[0]) ?? T.O) };
        if (name === 'Promise') return jtOfTypeNode(t.typeArguments?.[0]) ?? T.V;
        // a resumable body (`*#name$steps`) returns what its generator does
        if (name === 'Generator') return jtOfTypeNode(t.typeArguments?.[1]) ?? T.V;
        const sym = resolveSymbol(t.typeName);
        if (sym && sym.flags & ts.SymbolFlags.TypeParameter) {
            const tp = sym.declarations?.[0] as ts.TypeParameterDeclaration | undefined;
            return jtOfTypeNode(tp?.constraint) ?? T.O;
        }
        // a type alias is the type it names (JOGL's `GLenum = number`, `GLboolean = boolean`): not
        // an Object, which would box every GL argument through the glue
        if (sym && sym.flags & ts.SymbolFlags.TypeAlias) {
            const alias = sym.declarations?.find(ts.isTypeAliasDeclaration);
            if (alias && !alias.typeParameters) return jtOfTypeNode(alias.type) ?? T.O;
        }
        const decl = classDeclOfSymbol(sym);
        if (decl) {
            const id = classIdOf(decl);
            if (id === 'jvm/string#String' || id === '$lib#String') return T.S;
            return { k: 'R', c: id };
        }
        return T.O;
    }
    return T.O;
}

/** A value's type from the checker, for references (numbers are typed by expression shape). */
function jtOfType(type: ts.Type): JT {
    if (type.flags & ts.TypeFlags.Null || type.flags & ts.TypeFlags.Undefined) return T.N;
    if (type.flags & (ts.TypeFlags.Number | ts.TypeFlags.NumberLiteral)) return T.D;
    if (type.flags & (ts.TypeFlags.BigInt | ts.TypeFlags.BigIntLiteral)) return T.J;
    if (type.flags & (ts.TypeFlags.Boolean | ts.TypeFlags.BooleanLiteral)) return T.Z;
    if (type.flags & (ts.TypeFlags.String | ts.TypeFlags.StringLiteral)) return T.S;
    if (type.flags & ts.TypeFlags.Void) return T.V;
    if (type.isUnion()) {
        // `T | Promise<T>` (a call that may block) is a T
        const parts = type.types.map(jtOfType).filter((x) => x.k !== 'N' && x.k !== 'V');
        if (parts.length >= 1 && parts.every((p) => p.k === parts[0].k)) return parts[0];
        if (type.types.some((t) => t.flags & ts.TypeFlags.Void) && parts.length === 0) return T.V;
        return T.O;
    }
    if (type.flags & ts.TypeFlags.TypeParameter) {
        const c = checker.getBaseConstraintOfType(type);
        return c && c !== type ? jtOfType(c) : T.O;
    }
    const sym = type.getSymbol() ?? type.aliasSymbol;
    if (sym) {
        if (TYPED_ARRAYS[sym.name]) return { k: 'A', e: TYPED_ARRAYS[sym.name] };
        if (sym.name === 'Array' || sym.name === 'ReadonlyArray') {
            const args = checker.getTypeArguments(type as ts.TypeReference);
            return { k: 'A', e: elemOf(args[0] ? jtOfType(args[0]) : T.O) };
        }
        if (sym.name === 'Promise') {
            const args = checker.getTypeArguments(type as ts.TypeReference);
            return args[0] ? jtOfType(args[0]) : T.V;
        }
        const decl = classDeclOfSymbol(sym);
        if (decl) return { k: 'R', c: classIdOf(decl) };
    }
    return T.O;
}

// ---------------------------------------------------------------- IR builders

const I = (n: number) => ({ IntConst: n | 0 });
const LONG_MARK = '\u0001L';
const L = (n: bigint) => ({ LongConst: LONG_MARK + BigInt.asIntN(64, n).toString() });
function D(x: number): unknown {
    if (Number.isNaN(x)) return bin('DDiv', D(0), D(0), T.D);
    if (x === Infinity) return bin('DDiv', D(1), D(0), T.D);
    if (x === -Infinity) return bin('DDiv', D(-1), D(0), T.D);
    return { DoubleConst: x };
}
function bin(op: string, lhs: unknown, rhs: unknown, t: JT) {
    return { BinOp: { op, lhs, rhs, ty: irType(t) } };
}
function un(op: string, operand: unknown, t: JT) {
    return { UnOp: { op, operand, ty: irType(t) } };
}
const memberRef = (owner: string, name: string, descriptor: string) => ({ owner, name, descriptor, is_interface: false });
const trap = (msg: string) => {
    warn(msg);
    return { Invoke: { kind: 'Static', method: memberRef('$trap', msg, '()V'), receiver: null, args: [], ret_ty: 'Void' } };
};

interface Lowered {
    ir: unknown;
    jt: JT;
}

/** Converts a value between Java types the way the TypeScript would hold it. */
/**
 * The type a runtime (std) function takes an argument as, its parameter being `p`. A parameter
 * typed `unknown` or as a union (Java's overloads: `append(x: unknown)`, `indexOf(ch: unknown)`,
 * `new BigInteger(s, radix?)`) takes the argument as its own Java type, so it crosses as the
 * TypeScript passes it: an array as that array (the glue copies it across and back), a number as a
 * number, a long as a bigint, a boolean as a boolean, an unsigned int (`x >>> 0`) as the double
 * the TypeScript holds. As an Object, a primitive would be boxed by a glue call at every call, a
 * boolean would arrive as 1 or 0 and an unsigned int as a negative number.
 */
function runtimeParam(p: JT | undefined, a: JT, instanceOwner?: string): JT {
    if (p && p.k !== 'O') return p;
    // Collections and atomic references retain Object arguments by identity. A JS array
    // copy (or a temporary typed view) cannot be read back as the original Wasm array.
    if (a.k === 'A' && instanceOwner?.startsWith('java/util/')) return T.O;
    // a primitive array (the glue copies it) or an object array (a JS array of its elements, copied
    // back after the call: Arrays.sort sorts it)
    if (a.k === 'A') return a;
    if (a.k === 'U') return T.D;
    if (a.k === 'I' || a.k === 'Z' || a.k === 'F' || a.k === 'D' || a.k === 'J') return a;
    return p ?? T.O;
}

function conv(e: Lowered, to: JT): unknown {
    const f = e.jt;
    if (to.k === 'V' || to.k === 'O' || isRef(to)) {
        if (f.k === 'Z' && to.k === 'O') return e.ir;
        return e.ir;
    }
    if (f.k === to.k || (intLike(f) && intLike(to))) return e.ir;
    if (f.k === 'N' || f.k === 'O' || f.k === 'V') return e.ir;
    const k = `${f.k}>${to.k}`;
    switch (k) {
        case 'I>D':
        case 'Z>D':
            return un('I2D', e.ir, T.D);
        case 'U>D':
            return un('L2D', bin('LAnd', un('I2L', e.ir, T.J), L(0xffffffffn), T.J), T.D);
        case 'I>F':
        case 'Z>F':
        case 'U>F':
            return un('I2F', e.ir, T.F);
        case 'I>J':
        case 'Z>J':
            return un('I2L', e.ir, T.J);
        case 'U>J':
            return bin('LAnd', un('I2L', e.ir, T.J), L(0xffffffffn), T.J);
        case 'F>D':
            return un('F2D', e.ir, T.D);
        case 'D>F':
            return un('D2F', e.ir, T.F);
        case 'J>D':
            return un('L2D', e.ir, T.D);
        case 'J>F':
            return un('L2F', e.ir, T.F);
        case 'J>I':
        case 'J>Z':
            return un('L2I', e.ir, T.I);
        case 'D>J':
            return un('D2L', e.ir, T.J);
        case 'F>J':
            return un('F2L', e.ir, T.J);
        case 'D>I':
        case 'D>Z':
            // JS ToInt32 for |x| < 2^63
            return un('L2I', un('D2L', e.ir, T.J), T.I);
        case 'F>I':
        case 'F>Z':
            return un('L2I', un('F2L', e.ir, T.J), T.I);
    }
    if (to.k === 'U' && intLike(f)) return e.ir;
    warn(`no conversion ${k}`);
    return e.ir;
}

/** A numeric value read with JS's ToInt32 (operands of `|`, `&`, `^`, shifts). */
function toInt32(e: Lowered): unknown {
    return intLike(e.jt) ? e.ir : conv(e, T.I);
}

// ---------------------------------------------------------------- classes

const outClasses: OutClass[] = [];
const externals = new Map<string, External>();
const exportsWanted = new Set<string>();

function external(x: Omit<External, 'key'>): string {
    const key = `${x.kind}:${x.module}#${x.symbol}.${x.member}(${x.params.join('')})${x.ret}${x.await ? ':await' : ''}`;
    if (!externals.has(key)) externals.set(key, { key, ...x });
    return key;
}

interface FieldInfo {
    owner: string;
    name: string;
    jt: JT;
    isStatic: boolean;
    /** A `$fin` field: the class whose bag (`owner`, `<bag>$fin`) holds it. */
    bag?: string;
}

function fieldInfo(decl: ts.PropertyDeclaration): FieldInfo {
    const cls = decl.parent as ts.ClassDeclaration;
    const owner = classIdOf(cls);
    const name = (decl.name as ts.Identifier).text;
    let jt = jtOfTypeNode(decl.type);
    if (!jt) jt = decl.initializer ? jtOfType(checker.getTypeAtLocation(decl)) : T.O;
    return { owner, name, jt, isStatic: !!ts.getCombinedModifierFlags(decl) && (ts.getCombinedModifierFlags(decl) & ts.ModifierFlags.Static) !== 0 };
}

function paramJT(p: ts.ParameterDeclaration): JT {
    return jtOfTypeNode(p.type) ?? jtOfType(checker.getTypeAtLocation(p));
}

function methodSig(decl: ts.SignatureDeclaration): { params: JT[]; ret: JT; descriptor: string } {
    const params = decl.parameters.filter((p) => !(ts.isIdentifier(p.name) && p.name.text === 'this')).map(paramJT);
    let ret: JT;
    if (ts.isConstructorDeclaration(decl)) ret = T.V;
    else ret = jtOfTypeNode(decl.type) ?? (decl.type ? T.O : (() => {
        const sig = checker.getSignatureFromDeclaration(decl);
        return sig ? jtOfType(checker.getReturnTypeOfSignature(sig)) : T.V;
    })());
    return { params, ret, descriptor: '(' + params.map(desc).join('') + ')' + desc(ret) };
}

/**
 * A client method the decompiler made of two Java overloads (lazarus-ts `jdk_overload_guard`). The
 * runtime declares some JDK overloads as one method (`Component.createImage(producerOrWidth,
 * height?)`), so a client override of one, RuneScape Classic's `createImage(int, int)`, also takes
 * the other's arguments and opens by passing them on:
 * `if (typeof arg0 !== 'number') { return super.createImage(arg0); }`. As one method its first
 * parameter, `ImageProducer | int | null`, would be an Object, the int boxed at each call. It is
 * Java's two here: the override (`num`, the union's primitive first), the body after the guard; and
 * the other overload (`other`), the guard's call. A call takes the one its first argument is, as
 * javac chose; JavaScript's calls go through the mirror, which keeps the guard (glue.ts).
 */
interface OverloadGuard {
    /** The override's parameters. */
    num: JT[];
    /** The other overload's one parameter. */
    other: JT;
    guard: ts.IfStatement;
}
const overloadGuards = new Map<ts.Declaration, OverloadGuard | null>();
function overloadGuard(decl: ts.Declaration): OverloadGuard | null {
    let g = overloadGuards.get(decl);
    if (g !== undefined) return g;
    g = null;
    const first = ts.isMethodDeclaration(decl) && !hasMod(decl, ts.SyntaxKind.StaticKeyword) ? decl.body?.statements[0] : undefined;
    const p0 = (decl as ts.MethodDeclaration).parameters?.[0];
    if (first && ts.isIfStatement(first) && !first.elseStatement && p0 && ts.isIdentifier(p0.name) && p0.type && ts.isUnionTypeNode(p0.type)) {
        const c = first.expression;
        const then = ts.isBlock(first.thenStatement) && first.thenStatement.statements.length === 1 ? first.thenStatement.statements[0] : first.thenStatement;
        const call = ts.isReturnStatement(then) && then.expression && ts.isCallExpression(then.expression) ? then.expression : undefined;
        const isP0 = (n: ts.Node) => ts.isIdentifier(n) && n.text === (p0.name as ts.Identifier).text;
        if (
            ts.isBinaryExpression(c) &&
            c.operatorToken.kind === ts.SyntaxKind.ExclamationEqualsEqualsToken &&
            ts.isTypeOfExpression(c.left) &&
            isP0(c.left.expression) &&
            ts.isStringLiteral(c.right) &&
            c.right.text === 'number' &&
            call &&
            ts.isPropertyAccessExpression(call.expression) &&
            call.expression.expression.kind === ts.SyntaxKind.SuperKeyword &&
            call.expression.name.text === ((decl as ts.MethodDeclaration).name as ts.Identifier).text &&
            call.arguments.length === 1 &&
            isP0(call.arguments[0])
        ) {
            const parts = p0.type.types.map(jtOfTypeNode).filter((x): x is JT => !!x && x.k !== 'N');
            const nums = parts.filter((x) => !isRef(x));
            const refs = parts.filter(isRef);
            if (nums.length === 1 && refs.length === 1) g = { num: [nums[0], ...(decl as ts.MethodDeclaration).parameters.slice(1).map(paramJT)], other: refs[0], guard: first };
        }
    }
    overloadGuards.set(decl, g);
    return g;
}

function hasMod(n: ts.Node, k: ts.SyntaxKind) {
    return (ts.canHaveModifiers(n) ? ts.getModifiers(n) : undefined)?.some((m) => m.kind === k) ?? false;
}

/** The constructor overloads of a class with a `constructor(...$args)` dispatcher. */
function ctorOverloads(cls: ts.ClassDeclaration): ts.ConstructorDeclaration[] {
    return cls.members.filter((m): m is ts.ConstructorDeclaration => ts.isConstructorDeclaration(m) && !m.body);
}
function ctorImpl(cls: ts.ClassDeclaration): ts.ConstructorDeclaration | undefined {
    return cls.members.find((m): m is ts.ConstructorDeclaration => ts.isConstructorDeclaration(m) && !!m.body);
}
function isDispatcher(c: ts.ConstructorDeclaration | undefined) {
    return !!c && c.parameters.length === 1 && !!c.parameters[0].dotDotDotToken;
}

/** The descriptor a `new`/`super()` call resolves to on a client class. */
function ctorDescFor(cls: ts.ClassDeclaration, call: ts.CallLikeExpression): string {
    const sig = checker.getResolvedSignature(call);
    const decl = sig?.declaration;
    if (decl && ts.isConstructorDeclaration(decl)) return methodSig(decl).descriptor;
    const impl = ctorImpl(cls);
    if (impl && !isDispatcher(impl)) return methodSig(impl).descriptor;
    return '()V';
}

function superClassDecl(cls: ts.ClassLikeDeclaration): { id: string; decl: ts.ClassLikeDeclaration | ts.InterfaceDeclaration } | null {
    const h = cls.heritageClauses?.find((h) => h.token === ts.SyntaxKind.ExtendsKeyword);
    if (!h) return null;
    const decl = classDeclOfSymbol(resolveSymbol(h.types[0].expression));
    return decl ? { id: classIdOf(decl), decl } : null;
}

// ---------------------------------------------------------------- method lowering

interface Local {
    slot: number;
    jt: JT;
}

class MethodLowering {
    locals = new Map<ts.Symbol, Local>();
    nextSlot = 0;
    params: unknown[] = [];
    localsOut: unknown[] = [];
    usesException = false;
    /** In a resumable body, the local holding its thread's fiber. */
    fiberLocal: Local | null = null;
    labels = new Map<string, number>();
    /** A labeled `for` whose step runs after its body block: `continue label` breaks out of that block. */
    contAlias = new Map<number, number>();
    nextLabel = 1;
    nextTemp = 1;
    /** Loops whose unlabeled `continue` has to become a break out of the body block. */
    loops: Array<{ contLabel: number | null }> = [];
    /** Jumps leaving a try or catch must run its finally outside the protected region. */
    finallies: Array<{ loopDepth: number; firstLabel: number; exits: Array<{ label: number; jump: unknown }> }> = [];
    pre: unknown[][] = [];

    constructor(
        readonly cls: ts.ClassLikeDeclaration,
        readonly classId: string,
        readonly isStatic: boolean,
        readonly ret: JT,
    ) {
        if (!isStatic) this.nextSlot = 1;
    }

    addParam(p: ts.ParameterDeclaration, jt = paramJT(p)) {
        const sym = checker.getSymbolAtLocation(p.name)!;
        const slot = this.nextSlot++;
        this.locals.set(sym, { slot, jt });
        this.params.push({ slot, field_type: fieldType(jt), ir_type: irType(jt) });
    }

    declare(sym: ts.Symbol, jt: JT): Local {
        const slot = this.nextSlot++;
        const l = { slot, jt };
        this.locals.set(sym, l);
        this.localsOut.push([{ slot, bucket: bucket(jt) }, irType(jt)]);
        return l;
    }

    temp(jt: JT): Local {
        const slot = this.nextSlot++;
        this.localsOut.push([{ slot, bucket: bucket(jt) }, irType(jt)]);
        return { slot, jt };
    }

    localExpr(l: Local) {
        return { Local: [{ slot: l.slot, bucket: bucket(l.jt) }, irType(l.jt)] };
    }
    assignLocal(l: Local, value: unknown) {
        return { Ir: { AssignLocal: { dst: { slot: l.slot, bucket: bucket(l.jt) }, value } } };
    }

    // ---- statements

    block(stmts: readonly ts.Statement[]): unknown[] {
        const out: unknown[] = [];
        for (const s of stmts) out.push(...this.stmt(s));
        return out;
    }

    /** Lowers with pre-statements (hoisted `await`s) placed before the statement. */
    withPre(f: () => unknown[]): unknown[] {
        this.pre.push([]);
        const body = f();
        const pre = this.pre.pop()!;
        return [...pre, ...body];
    }

    stmt(s: ts.Statement): unknown[] {
        noteLocation(s);
        if (ts.isBlock(s)) return [{ Block: this.block(s.statements) }];
        if (ts.isEmptyStatement(s)) return [];
        if (ts.isVariableStatement(s)) {
            const out: unknown[] = [];
            for (const d of s.declarationList.declarations) {
                if (!ts.isIdentifier(d.name)) {
                    out.push({ Ir: { Expr: trap('destructuring declaration') } });
                    continue;
                }
                const sym = checker.getSymbolAtLocation(d.name)!;
                const declared = jtOfTypeNode(d.type);
                if (!d.initializer) {
                    this.declare(sym, declared ?? jtOfType(checker.getTypeAtLocation(d.name)));
                    continue;
                }
                out.push(
                    ...this.withPre(() => {
                        const v = this.expr(d.initializer!, declared ?? undefined);
                        const l = this.declare(sym, declared ?? (v.jt.k === 'N' ? jtOfType(checker.getTypeAtLocation(d.name)) : v.jt));
                        return [this.assignLocal(l, conv(v, l.jt))];
                    }),
                );
            }
            return out;
        }
        if (ts.isExpressionStatement(s)) return this.withPre(() => this.exprStmt(s.expression));
        if (ts.isIfStatement(s)) {
            return this.withPre(() => {
                const cond = this.cond(s.expression);
                return [{ If: { cond, then_body: this.stmtList(s.thenStatement), else_body: s.elseStatement ? this.stmtList(s.elseStatement) : [] } }];
            });
        }
        if (ts.isWhileStatement(s)) {
            this.loops.push({ contLabel: null });
            const cond = this.condNoPre(s.expression);
            const body = this.stmtList(s.statement);
            this.loops.pop();
            return [{ While: { cond, body } }];
        }
        if (ts.isDoStatement(s)) {
            this.loops.push({ contLabel: null });
            const body = this.stmtList(s.statement);
            const cond = this.condNoPre(s.expression);
            this.loops.pop();
            return [{ DoWhile: { body, cond } }];
        }
        if (ts.isForStatement(s)) return this.forStmt(s, null);
        if (ts.isLabeledStatement(s)) {
            const id = this.nextLabel++;
            this.labels.set(s.label.text, id);
            if (ts.isForStatement(s.statement)) {
                // the label on the loop itself (its init before it), so `continue label` finds it
                const out = this.forStmt(s.statement, id);
                const loop = out.pop();
                return [...out, { Labeled: { label: id, body: loop } }];
            }
            const inner = this.stmt(s.statement);
            return [{ Labeled: { label: id, body: inner.length === 1 ? inner[0] : { Block: inner } } }];
        }
        if (ts.isBreakStatement(s)) {
            const label = s.label && this.labels.get(s.label.text);
            return [this.throughFinally(label === undefined ? 'Break' : { BreakLabel: label }, label)];
        }
        if (ts.isContinueStatement(s)) {
            if (s.label) {
                const lid = this.labels.get(s.label.text)!;
                const alias = this.contAlias.get(lid);
                return [this.throughFinally(alias !== undefined ? { BreakLabel: alias } : { ContinueLabel: lid }, lid)];
            }
            const loop = this.loops[this.loops.length - 1];
            return [this.throughFinally(loop?.contLabel ? { BreakLabel: loop.contLabel } : 'Continue', undefined)];
        }
        if (ts.isReturnStatement(s)) {
            return this.withPre(() => {
                if (!s.expression || this.ret.k === 'V') {
                    const side = s.expression ? this.exprStmt(s.expression) : [];
                    return [...side, this.throughFinally({ Return: null }, 'return')];
                }
                const v = conv(this.expr(s.expression, this.ret), this.ret);
                if (this.finallies.length) {
                    const t = this.temp(this.ret);
                    return [this.assignLocal(t, v), this.throughFinally({ Return: this.localExpr(t) }, 'return')];
                }
                return [{ Return: v }];
            });
        }
        if (ts.isThrowStatement(s)) return this.withPre(() => [{ Throw: this.expr(s.expression).ir }]);
        if (ts.isTryStatement(s)) return this.tryStmt(s);
        if (ts.isSwitchStatement(s)) return this.switchStmt(s);
        return [{ Ir: { Expr: trap(`statement ${ts.SyntaxKind[s.kind]}`) } }];
    }

    stmtList(s: ts.Statement): unknown[] {
        if (ts.isBlock(s)) return this.block(s.statements);
        return this.stmt(s);
    }

    /** Each inner exit continues at the next outer cleanup. A label created inside a try stays inside it. */
    throughFinally(jump: unknown, target: 'return' | number | undefined): unknown {
        for (const f of this.finallies) {
            if (target === undefined ? f.loopDepth < this.loops.length : target !== 'return' && target >= f.firstLabel) continue;
            const label = this.nextLabel++;
            f.exits.push({ label, jump });
            jump = { BreakLabel: label };
        }
        return jump;
    }

    forStmt(s: ts.ForStatement, label: number | null): unknown[] {
        const out: unknown[] = [];
        if (s.initializer) {
            if (ts.isVariableDeclarationList(s.initializer)) {
                out.push(...this.stmt(ts.factory.createVariableStatement(undefined, s.initializer)));
            } else out.push(...this.exprStmt(s.initializer));
        }
        const steps: ts.Expression[] = [];
        const collect = (e: ts.Expression) => {
            if (ts.isBinaryExpression(e) && e.operatorToken.kind === ts.SyntaxKind.CommaToken) {
                collect(e.left);
                collect(e.right);
            } else steps.push(e);
        };
        if (s.incrementor) collect(s.incrementor);
        const cond = s.condition ? this.condNoPre(s.condition) : { IntCmp: { op: 'Eq', lhs: I(0), rhs: I(0) } };
        const stepStmts = steps.flatMap((e) => this.exprStmt(e));
        const simpleStep = stepStmts.length <= 1 && stepStmts.every((st) => (st as { Ir?: unknown }).Ir);
        if (simpleStep) {
            this.loops.push({ contLabel: null });
            const body = this.stmtList(s.statement);
            this.loops.pop();
            const step = stepStmts.length ? (stepStmts[0] as { Ir: unknown }).Ir : null;
            out.push({ For: { init: null, cond, step, body } });
        } else {
            const cont = this.nextLabel++;
            if (label !== null) this.contAlias.set(label, cont);
            this.loops.push({ contLabel: cont });
            const body = this.stmtList(s.statement);
            this.loops.pop();
            out.push({ While: { cond, body: [{ Labeled: { label: cont, body: { Block: body } } }, ...stepStmts] } });
        }
        void label;
        return out;
    }

    tryStmt(s: ts.TryStatement): unknown[] {
        // Abrupt exits from the catch also have to run this finally.
        if (s.finallyBlock) this.finallies.push({ loopDepth: this.loops.length, firstLabel: this.nextLabel, exits: [] });
        const tryBody = this.block(s.tryBlock.statements);
        let result: unknown[] = [{ Block: tryBody }];
        if (s.catchClause) {
            this.usesException = true;
            const c = s.catchClause;
            const body: unknown[] = [];
            if (c.variableDeclaration && ts.isIdentifier(c.variableDeclaration.name)) {
                const sym = checker.getSymbolAtLocation(c.variableDeclaration.name)!;
                const l = this.declare(sym, T.O);
                body.push(this.assignLocal(l, { StackReg: [{ slot: 0, bucket: 'Ref' }, { Ref: 'java/lang/Object' }] }));
            }
            body.push(...this.block(c.block.statements));
            // a catch that takes only checked exceptions (IOException, ...) never takes what a trap
            // becomes: the backend needs no trampoline for it
            result = [{ TryCatch: { try_body: tryBody, catches: [{ catch_type: catchesCheckedOnly(c) ? '$checked' : null, body }] } }];
        }
        if (s.finallyBlock) {
            const { exits } = this.finallies.pop()!;
            // on an exception: run the finally body and rethrow; on the normal path: run it after
            this.usesException = true;
            const ex = this.temp(T.O);
            const fin = this.block(s.finallyBlock.statements);
            const finEx = this.block(s.finallyBlock.statements);
            result = [
                {
                    TryCatch: {
                        try_body: result,
                        catches: [
                            {
                                catch_type: null,
                                body: [
                                    this.assignLocal(ex, { StackReg: [{ slot: 0, bucket: 'Ref' }, { Ref: 'java/lang/Object' }] }),
                                    ...finEx,
                                    { Throw: this.localExpr(ex) },
                                ],
                            },
                        ],
                    },
                },
                ...fin,
            ];
            // Branch out to the cleanup. A throw from it must neither enter this catch nor
            // run this same finally again. No dispatch variable or test on the normal path.
            if (exits.length) {
                const done = this.nextLabel++;
                result.push({ BreakLabel: done });
                for (const { label, jump } of exits) {
                    result = [{ Labeled: { label, body: { Block: result } } }, ...this.block(s.finallyBlock.statements), jump];
                }
                result = [{ Labeled: { label: done, body: { Block: result } } }];
            }
        }
        return result;
    }

    switchStmt(s: ts.SwitchStatement): unknown[] {
        return this.withPre(() => {
            const e = this.expr(s.expression);
            const cases: unknown[] = [];
            let deflt: unknown[] = [];
            let keys: number[] = [];
            for (const clause of s.caseBlock.clauses) {
                const stmts = clause.statements.flatMap((st) => (ts.isBlock(st) ? [...st.statements] : [st]));
                // a case ends with `break` (no fall-through in lazarus's output)
                const last = stmts[stmts.length - 1];
                const body = last && ts.isBreakStatement(last) && !last.label ? stmts.slice(0, -1) : stmts;
                if (ts.isDefaultClause(clause)) {
                    if (keys.length) warn('switch: cases falling into default');
                    deflt = this.block(body);
                    continue;
                }
                keys.push(this.constInt(clause.expression));
                if (stmts.length === 0) continue; // falls into the next case: shares its body
                cases.push([keys, this.block(body)]);
                keys = [];
            }
            return [{ Switch: { expr: conv(e, T.I), cases, default: deflt } }];
        });
    }

    constInt(e: ts.Expression): number {
        if (ts.isNumericLiteral(e)) return Number(e.text) | 0;
        if (ts.isPrefixUnaryExpression(e) && e.operator === ts.SyntaxKind.MinusToken) return -this.constInt(e.operand) | 0;
        if (ts.isParenthesizedExpression(e)) return this.constInt(e.expression);
        const v = checker.getConstantValue(e as ts.PropertyAccessExpression);
        if (typeof v === 'number') return v | 0;
        warn(`switch key ${e.getText()}`);
        return 0;
    }

    // ---- expression statements

    exprStmt(e: ts.Expression): unknown[] {
        while (ts.isParenthesizedExpression(e)) e = e.expression;
        if (ts.isVoidExpression(e)) return this.exprStmt(e.expression);
        if (ts.isAwaitExpression(e)) return [{ Ir: { Expr: this.awaitExpr(e, undefined, true).ir } }];
        if (ts.isYieldExpression(e)) {
            const v = this.yieldExpr(e);
            const out: unknown[] = [{ Ir: { Expr: v.ir } }];
            if (v.jt.k === 'V' && this.fiberLocal) return this.thenFiber(out, this.localExpr(this.fiberLocal));
            return out;
        }
        if (ts.isBinaryExpression(e)) {
            const op = e.operatorToken.kind;
            if (op === ts.SyntaxKind.EqualsToken) return this.assign(e.left, e.right, null);
            const compound = COMPOUND[op];
            if (compound) return this.assign(e.left, e.right, compound);
            if (op === ts.SyntaxKind.CommaToken) return [...this.exprStmt(e.left), ...this.exprStmt(e.right)];
        }
        if ((ts.isPostfixUnaryExpression(e) || ts.isPrefixUnaryExpression(e)) && (e.operator === ts.SyntaxKind.PlusPlusToken || e.operator === ts.SyntaxKind.MinusMinusToken)) {
            const delta = e.operator === ts.SyntaxKind.PlusPlusToken ? 1 : -1;
            return this.assignOp(e.operand, delta);
        }
        // ($mp = call(), $mp instanceof Promise) ? ObjectOps.useFiber(f, await $mp) : $mp
        const maybe = this.maybeAsync(e);
        if (maybe) return maybe;
        if (ts.isCallExpression(e) && this.isUseFiber(e)) {
            const out = this.exprStmt(e.arguments[1]);
            return this.thenFiber(out, conv(this.expr(e.arguments[0]), T.D));
        }
        if (ts.isConditionalExpression(e)) {
            return [{ If: { cond: this.cond(e.condition), then_body: this.exprStmt(e.whenTrue), else_body: this.exprStmt(e.whenFalse) } }];
        }
        // `arr.fill(v[, start[, end]])` on a client array: a loop (the array is a wasm array)
        if (ts.isCallExpression(e) && ts.isPropertyAccessExpression(e.expression) && e.expression.name.text === 'fill') {
            // java.util.Arrays.fill(arr, v) / (arr, from, to, v): the same loop
            if (isStdClassRef(e.expression.expression, 'Arrays')) {
                const [array, ...rest] = e.arguments;
                const arr = this.expr(array);
                if (arr.jt.k === 'A') return this.fillLoop(arr, rest.length === 3 ? [rest[2], rest[0], rest[1]] : rest);
            } else if (jtOfType(checker.getTypeAtLocation(e.expression.expression)).k === 'A') {
                // (a static fill of a client class, such as bouncycastle's Arrays, is a call)
                const arr = this.expr(e.expression.expression);
                if (arr.jt.k === 'A') return this.fillLoop(arr, e.arguments);
            }
        }
        const v = this.expr(e, undefined, true);
        return [{ Ir: { Expr: v.ir } }];
    }

    fillLoop(arr: Lowered, args: readonly ts.Expression[]): unknown[] {
        const elem = (arr.jt as { k: 'A'; e: Elem }).e;
        const et = jtOfElem(elem);
        const a = this.temp(arr.jt);
        const v = this.temp(et);
        const i = this.temp(T.I);
        const n = this.temp(T.I);
        const out: unknown[] = [this.assignLocal(a, arr.ir), this.assignLocal(v, conv(this.expr(args[0], et), et))];
        out.push(this.assignLocal(i, args[1] ? toInt32(this.expr(args[1], T.I)) : I(0)));
        out.push(this.assignLocal(n, args[2] ? toInt32(this.expr(args[2], T.I)) : { ArrayLength: this.localExpr(a) }));
        out.push({
            While: {
                cond: { IntCmp: { op: 'Lt', lhs: this.localExpr(i), rhs: this.localExpr(n) } },
                body: [
                    { Ir: { ArrayStore: { elem, array: this.localExpr(a), index: this.localExpr(i), value: this.localExpr(v) } } },
                    this.assignLocal(i, bin('IAdd', this.localExpr(i), I(1), T.I)),
                ],
            },
        });
        return out;
    }

    isUseFiber(e: ts.CallExpression) {
        return ts.isPropertyAccessExpression(e.expression) && e.expression.name.text === 'useFiber' && e.expression.expression.getText() === 'ObjectOps';
    }

    setFiber(arg: ts.Expression) {
        const key = external({ kind: 'static', module: 'jvm/object', symbol: 'ObjectOps', member: 'setFiber', params: ['D'], ret: 'V', await: false });
        return { Invoke: { kind: 'Static', method: memberRef('$ext', key, '(D)V'), receiver: null, args: [conv(this.expr(arg), T.D)], ret_ty: 'Void' } };
    }

    maybeAsync(e: ts.Expression): unknown[] | null {
        if (!ts.isConditionalExpression(e)) return null;
        let c = e.condition;
        while (ts.isParenthesizedExpression(c)) c = c.expression;
        if (!ts.isBinaryExpression(c) || c.operatorToken.kind !== ts.SyntaxKind.CommaToken) return null;
        const assign = c.left;
        if (!ts.isBinaryExpression(assign) || assign.operatorToken.kind !== ts.SyntaxKind.EqualsToken || assign.left.getText() !== '$mp') return null;
        // the call is waited for: it suspends in place when it blocks
        let right = assign.right;
        while (ts.isParenthesizedExpression(right)) right = right.expression;
        const out = ts.isCallExpression(right) ? [{ Ir: { Expr: this.call(right, undefined, true, true).ir } }] : this.exprStmt(assign.right);
        let t = e.whenTrue;
        while (ts.isParenthesizedExpression(t) || ts.isAsExpression(t)) t = (t as ts.ParenthesizedExpression).expression;
        // the fiber set again after: the one useFiber names, or in a resumable body (`yield*
        // suspendOn($mp)`, which runWithSuspension resumes on its fiber) the body's
        const fiber = this.fiberAfter(t);
        return fiber ? this.thenFiber(out, fiber) : out;
    }

    /**
     * `($mp = call(), $mp instanceof Promise) ? ObjectOps.useFiber(f, await $mp) : $mp` as a value:
     * the call (which suspends in place here), then the fiber set again, as `useFiber(f, call())`.
     */
    maybeAsyncValue(e: ts.ConditionalExpression, want?: JT): Lowered | null {
        let c = e.condition;
        while (ts.isParenthesizedExpression(c)) c = c.expression;
        if (!ts.isBinaryExpression(c) || c.operatorToken.kind !== ts.SyntaxKind.CommaToken) return null;
        const assign = c.left;
        if (!ts.isBinaryExpression(assign) || assign.operatorToken.kind !== ts.SyntaxKind.EqualsToken || assign.left.getText() !== '$mp') return null;
        let t = e.whenTrue;
        while (ts.isParenthesizedExpression(t) || ts.isAsExpression(t)) t = (t as ts.ParenthesizedExpression).expression;
        // the result's type: what the false branch casts `$mp` to
        let f = e.whenFalse;
        while (ts.isParenthesizedExpression(f)) f = f.expression;
        const declared = ts.isAsExpression(f) ? jtOfTypeNode(f.type) : null;
        let right = assign.right;
        while (ts.isParenthesizedExpression(right)) right = right.expression;
        const v = ts.isCallExpression(right) ? this.call(right, declared ?? want, false, true) : this.expr(assign.right, declared ?? want);
        const vt = declared && declared.k !== 'O' ? declared : v.jt;
        const fiberIr = this.fiberAfter(t);
        if (!fiberIr || vt.k === 'V') return { ir: conv(v, vt), jt: vt };
        const fiber = fiberIr;
        const vd = desc(vt.k === 'N' ? T.O : vt);
        const key = external({ kind: 'static', module: 'jvm/object', symbol: 'ObjectOps', member: 'useFiber', params: ['D', vd], ret: vd, await: false });
        return { ir: { Invoke: { kind: 'Static', method: memberRef('$ext', key, `(D${vd})${vd}`), receiver: null, args: [fiber, conv(v, vt)], ret_ty: irType(jtOfDesc(vd)) } }, jt: jtOfDesc(vd) };
    }

    /** The fiber a maybe-async call's waiting branch sets again (IR), if any. */
    fiberAfter(t: ts.Expression): unknown | null {
        if (ts.isCallExpression(t) && this.isUseFiber(t)) return conv(this.expr(t.arguments[0]), T.D);
        if (ts.isYieldExpression(t) && this.fiberLocal) return this.localExpr(this.fiberLocal);
        return null;
    }

    /**
     * Statements, then the fiber set again: one call statement as `$fiber` (the backend sets the
     * fiber only if the call may suspend), else a setFiber after them.
     */
    thenFiber(stmts: unknown[], fiber: unknown): unknown[] {
        const key = external({ kind: 'static', module: 'jvm/object', symbol: 'ObjectOps', member: 'setFiber', params: ['D'], ret: 'V', await: false });
        const only = stmts.length === 1 ? (stmts[0] as { Ir?: { Expr?: unknown } }).Ir?.Expr : undefined;
        if (only !== undefined) return [{ Ir: { Expr: { Invoke: { kind: 'Static', method: memberRef('$fiber', key, '(D)V'), receiver: null, args: [fiber, only], ret_ty: 'Void' } } } }];
        return [...stmts, { Ir: { Expr: this.setFiberIr(fiber) } }];
    }

    setFiberIr(fiber: unknown) {
        const key = external({ kind: 'static', module: 'jvm/object', symbol: 'ObjectOps', member: 'setFiber', params: ['D'], ret: 'V', await: false });
        return { Invoke: { kind: 'Static', method: memberRef('$ext', key, '(D)V'), receiver: null, args: [fiber], ret_ty: 'Void' } };
    }

    /** `target = value` or `target op= value`. */
    assign(target: ts.Expression, valueNode: ts.Expression, op: string | null): unknown[] {
        while (ts.isParenthesizedExpression(target)) target = target.expression;
        const read = () => this.expr(target);
        const value = (want: JT): unknown => {
            if (!op) return conv(this.expr(valueNode, want), want);
            return conv(this.arith(op, read(), this.expr(valueNode), want), want);
        };
        if (ts.isIdentifier(target)) {
            const sym = resolveSymbol(target);
            const l = sym && this.locals.get(sym);
            if (l) return [this.assignLocal(l, value(l.jt))];
        }
        if (ts.isPropertyAccessExpression(target)) {
            const f = this.fieldOf(target);
            if (f) {
                if (f.isStatic) {
                    // a client class's (its id has a `#` too when its file is named otherwise)
                    if (!clientClasses.has(f.owner) && !interfaceStatics.has(f.owner)) return [{ Ir: { Expr: this.externalPut(f, target, value(f.jt)) } }];
                    return [{ Ir: { PutStatic: { field: memberRef(f.owner, f.name, desc(f.jt)), value: value(f.jt) } } }];
                }
                const recv = this.expr(target.expression).ir;
                if (!ownField(f)) return [{ Ir: { Expr: this.externalPut(f, target, value(f.jt), recv) } }];
                return [{ Ir: { PutField: { field: memberRef(f.owner, f.name, desc(f.jt)), receiver: fieldRecv(f, recv), value: value(f.jt) } } }];
            }
        }
        if (ts.isElementAccessExpression(target)) {
            const arr = this.expr(target.expression);
            if (arr.jt.k === 'A') {
                const et = jtOfElem(arr.jt.e);
                return [{ Ir: { Expr: uncheckedSet(arr, toInt32(this.expr(target.argumentExpression, T.I)), value(et)) } }];
            }
        }
        if (ts.isNonNullExpression(target)) return this.assign(target.expression, valueNode, op);
        return [{ Ir: { Expr: trap(`assignment to ${ts.SyntaxKind[target.kind]} ${target.getText().slice(0, 40)}`) } }];
    }

    /** `x++` / `x--` as a statement. */
    assignOp(target: ts.Expression, delta: number): unknown[] {
        const t = this.expr(target);
        const one: Lowered = t.jt.k === 'J' ? { ir: L(BigInt(delta)), jt: T.J } : t.jt.k === 'D' || t.jt.k === 'F' ? { ir: D(delta), jt: T.D } : { ir: I(delta), jt: T.I };
        const sum = this.arith('+', t, one, t.jt);
        // re-lowers the target as a store of `target + delta`
        const fake = { kind: 'precomputed', ir: conv(sum, t.jt) };
        return this.storeTo(target, fake.ir, t.jt);
    }

    storeTo(target: ts.Expression, ir: unknown, jt: JT): unknown[] {
        while (ts.isParenthesizedExpression(target) || ts.isNonNullExpression(target)) target = target.expression;
        if (ts.isIdentifier(target)) {
            const sym = resolveSymbol(target);
            const l = sym && this.locals.get(sym);
            if (l) return [this.assignLocal(l, ir)];
        }
        if (ts.isPropertyAccessExpression(target)) {
            const f = this.fieldOf(target);
            if (f) {
                if (f.isStatic) return [{ Ir: { PutStatic: { field: memberRef(f.owner, f.name, desc(f.jt)), value: ir } } }];
                return [{ Ir: { PutField: { field: memberRef(f.owner, f.name, desc(f.jt)), receiver: fieldRecv(f, this.expr(target.expression).ir), value: ir } } }];
            }
        }
        if (ts.isElementAccessExpression(target)) {
            const arr = this.expr(target.expression);
            if (arr.jt.k === 'A') return [{ Ir: { Expr: uncheckedSet(arr, toInt32(this.expr(target.argumentExpression, T.I)), ir) } }];
        }
        void jt;
        return [{ Ir: { Expr: trap(`store to ${target.getText().slice(0, 40)}`) } }];
    }

    externalPut(f: FieldInfo, target: ts.PropertyAccessExpression, value: unknown, recv?: unknown) {
        const [module, symbol] = splitId(f.owner);
        const key = external({ kind: f.isStatic ? 'putstatic' : 'putfield', module, symbol, member: f.name, params: [desc(f.jt)], ret: 'V', await: false });
        void target;
        return {
            Invoke: {
                kind: f.isStatic ? 'Static' : 'Virtual',
                method: memberRef('$ext', key, `(${desc(f.jt)})V`),
                receiver: recv ?? null,
                args: [value],
                ret_ty: 'Void',
            },
        };
    }

    // ---- conditions

    condNoPre(e: ts.Expression): unknown {
        this.pre.push([]);
        const c = this.cond(e);
        const pre = this.pre.pop()!;
        if (pre.length) warn('await inside a loop condition');
        return c;
    }

    cond(e: ts.Expression): unknown {
        while (ts.isParenthesizedExpression(e)) e = e.expression;
        if (ts.isPrefixUnaryExpression(e) && e.operator === ts.SyntaxKind.ExclamationToken) return invert(this.cond(e.operand));
        if (ts.isBinaryExpression(e)) {
            const k = e.operatorToken.kind;
            if (k === ts.SyntaxKind.AmpersandAmpersandToken) return { And: [this.cond(e.left), this.cond(e.right)] };
            if (k === ts.SyntaxKind.BarBarToken) return { Or: [this.cond(e.left), this.cond(e.right)] };
            const cmp = CMP[k];
            if (cmp) return this.compare(cmp, e.left, e.right);
            if (k === ts.SyntaxKind.InstanceOfKeyword) return { IntCmp: { op: 'Ne', lhs: this.instanceOf(e), rhs: I(0) } };
        }
        const v = this.expr(e);
        if (v.jt.k === 'Z' || intLike(v.jt)) return { IntCmp: { op: 'Ne', lhs: v.ir, rhs: I(0) } };
        if (isRef(v.jt)) return { IsNull: { is_null: false, expr: v.ir } };
        if (v.jt.k === 'D' || v.jt.k === 'F') return this.cmpNumbers('Ne', v, { ir: D(0), jt: T.D });
        if (v.jt.k === 'J') return { IntCmp: { op: 'Ne', lhs: bin('LCmp', v.ir, L(0n), T.I), rhs: I(0) } };
        return { IntCmp: { op: 'Ne', lhs: conv(v, T.I), rhs: I(0) } };
    }

    compare(op: string, ln: ts.Expression, rn: ts.Expression): unknown {
        // `typeof x === 'string'`
        const strip = (n: ts.Expression) => {
            while (ts.isParenthesizedExpression(n)) n = n.expression;
            return n;
        };
        const [tl, tr] = [strip(ln), strip(rn)];
        if ((ts.isTypeOfExpression(tl) && ts.isStringLiteral(tr)) || (ts.isTypeOfExpression(tr) && ts.isStringLiteral(tl))) {
            const [to, lit] = ts.isTypeOfExpression(tl) ? [tl, tr as ts.StringLiteral] : [tr as ts.TypeOfExpression, tl as ts.StringLiteral];
            const v = this.expr(to.expression);
            const is = this.callExternalStatic('$glue', 'js', 'typeIs', [v, { ir: { StringConst: lit.text }, jt: T.S }], ['Ljava/lang/Object;', 'Ljava/lang/String;'], T.Z);
            return { IntCmp: { op: op === 'Eq' ? 'Ne' : 'Eq', lhs: is, rhs: I(0) } };
        }
        const isNull = (n: ts.Expression) => n.kind === ts.SyntaxKind.NullKeyword || (ts.isIdentifier(n) && n.text === 'undefined');
        if (isNull(rn) || isNull(ln)) {
            const other = isNull(rn) ? ln : rn;
            const v = this.expr(other);
            if (!isRef(v.jt)) return { IntCmp: { op: op === 'Eq' ? 'Ne' : 'Eq', lhs: I(0), rhs: I(0) } };
            return { IsNull: { is_null: op === 'Eq', expr: v.ir } };
        }
        const l = this.expr(ln);
        const r = this.expr(rn);
        if (l.jt.k === 'S' || r.jt.k === 'S') {
            // `===` on strings compares their text in JS
            const eq = this.callExternalStatic('$glue', 'str', 'eq', [l, r], ['Ljava/lang/Object;', 'Ljava/lang/Object;'], T.Z);
            return { IntCmp: { op: op === 'Eq' ? 'Ne' : 'Eq', lhs: eq, rhs: I(0) } };
        }
        if (isRef(l.jt) || isRef(r.jt)) return { RefCmp: { eq: op === 'Eq', lhs: l.ir, rhs: r.ir } };
        return this.cmpNumbers(op, l, r);
    }

    cmpNumbers(op: string, l: Lowered, r: Lowered): unknown {
        const k = numKind(l.jt, r.jt);
        if (k === 'I') return { IntCmp: { op, lhs: conv(l, T.I), rhs: conv(r, T.I) } };
        if (k === 'J') return { IntCmp: { op, lhs: bin('LCmp', conv(l, T.J), conv(r, T.J), T.I), rhs: I(0) } };
        // NaN compares false: cmpg for < and <=, cmpl for > and >=
        const g = op === 'Lt' || op === 'Le';
        if (k === 'F') return { IntCmp: { op, lhs: bin(g ? 'FCmpG' : 'FCmpL', conv(l, T.F), conv(r, T.F), T.I), rhs: I(0) } };
        return { IntCmp: { op, lhs: bin(g ? 'DCmpG' : 'DCmpL', conv(l, T.D), conv(r, T.D), T.I), rhs: I(0) } };
    }

    // ---- expressions

    /** Lowers an expression. `want` hints the type a literal should take. */
    expr(e: ts.Expression, want?: JT, discard = false): Lowered {
        switch (e.kind) {
            case ts.SyntaxKind.NumericLiteral: {
                const text = (e as ts.NumericLiteral).text;
                const n = Number(text);
                if (want && (want.k === 'D' || want.k === 'F')) return { ir: want.k === 'F' ? { FloatConst: Math.fround(n) } : D(n), jt: want };
                if (want?.k === 'J') return { ir: L(BigInt(Math.trunc(n))), jt: T.J };
                if (Number.isInteger(n) && n >= -2147483648 && n <= 4294967295 && !/[.eE]/.test(text)) {
                    return { ir: I(n), jt: n > 2147483647 ? T.U : T.I };
                }
                return { ir: D(n), jt: T.D };
            }
            case ts.SyntaxKind.BigIntLiteral:
                return { ir: L(BigInt((e as ts.BigIntLiteral).text.slice(0, -1))), jt: T.J };
            case ts.SyntaxKind.StringLiteral:
            case ts.SyntaxKind.NoSubstitutionTemplateLiteral:
                return { ir: { StringConst: (e as ts.StringLiteral).text }, jt: T.S };
            case ts.SyntaxKind.TrueKeyword:
                return { ir: I(1), jt: T.Z };
            case ts.SyntaxKind.FalseKeyword:
                return { ir: I(0), jt: T.Z };
            case ts.SyntaxKind.NullKeyword:
                return { ir: 'Null', jt: T.N };
            case ts.SyntaxKind.ThisKeyword:
                return { ir: { This: this.classId }, jt: { k: 'R', c: this.classId } };
        }
        if (ts.isParenthesizedExpression(e) || ts.isNonNullExpression(e)) return this.expr(e.expression, want, discard);
        if (ts.isAwaitExpression(e)) return this.awaitExpr(e, want, discard);
        if (ts.isYieldExpression(e)) return this.yieldExpr(e, want);
        if (ts.isAsExpression(e) || ts.isTypeAssertionExpression(e)) return this.cast(e.expression, e.type, want);
        if (ts.isIdentifier(e)) return this.identifier(e);
        if (ts.isPropertyAccessExpression(e)) return this.propertyAccess(e);
        if (ts.isElementAccessExpression(e)) {
            const arr = this.expr(e.expression);
            if (arr.jt.k !== 'A') return { ir: trap(`index of ${e.expression.getText().slice(0, 30)}`), jt: T.O };
            // a plain `a[i]` is an access lazarus proved in range (else it prints arrayAt*): unchecked
            return { ir: uncheckedGet(arr, toInt32(this.expr(e.argumentExpression, T.I))), jt: jtOfElem(arr.jt.e) };
        }
        if (ts.isCallExpression(e)) return this.call(e, want, discard);
        if (ts.isNewExpression(e)) return this.newExpr(e);
        if (ts.isBinaryExpression(e)) return this.binary(e, want);
        if (ts.isPrefixUnaryExpression(e)) return this.prefix(e, want);
        if (ts.isPostfixUnaryExpression(e)) return this.postfix(e);
        if (ts.isConditionalExpression(e)) {
            const maybe = this.maybeAsyncValue(e, want);
            if (maybe) return maybe;
            const cond = this.cond(e.condition);
            const a = this.expr(e.whenTrue, want);
            const b = this.expr(e.whenFalse, want);
            const jt = unify(a.jt, b.jt);
            return { ir: { Ternary: { cond, then_expr: conv(a, jt), else_expr: conv(b, jt), ty: irType(jt) } }, jt };
        }
        if (ts.isArrayLiteralExpression(e)) {
            const ctx = want ?? jtOfType(checker.getContextualType(e) ?? checker.getTypeAtLocation(e));
            const elemJt = ctx.k === 'A' ? jtOfElem(ctx.e) : T.O;
            const elems = e.elements.map((x) => conv(this.expr(x, elemJt), elemJt));
            return { ir: { ArrayInit: { elem: elemOf(elemJt), elements: elems } }, jt: { k: 'A', e: elemOf(elemJt) } };
        }
        if (ts.isTemplateExpression(e)) {
            const parts: unknown[] = [{ StringConst: e.head.text }];
            for (const span of e.templateSpans) {
                parts.push(this.stringPart(this.expr(span.expression)));
                if (span.literal.text) parts.push({ StringConst: span.literal.text });
            }
            return { ir: { StringConcat: parts }, jt: T.S };
        }
        if (ts.isObjectLiteralExpression(e) && e.properties.length === 0) {
            // `{}`: a plain lock object (java.lang.Object)
            const key = external({ kind: 'new', module: '$glue', symbol: 'Object', member: '<init>', params: [], ret: 'Ljava/lang/Object;', await: false });
            return { ir: { NewExternal: { class: '$glue#Object', ctor_desc: key, args: [] } }, jt: T.O };
        }
        if (ts.isTypeOfExpression(e)) return { ir: trap('typeof'), jt: T.S };
        if (ts.isVoidExpression(e)) {
            const v = this.expr(e.expression, undefined, true);
            void v;
            return { ir: trap('void as a value'), jt: T.V };
        }
        return { ir: trap(`expression ${ts.SyntaxKind[e.kind]}`), jt: T.O };
    }

    /** `yield* suspendOn(x)` in a resumable body: `x`, then the fiber set again. */
    yieldExpr(e: ts.YieldExpression, want?: JT): Lowered {
        let inner = e.expression;
        while (inner && (ts.isParenthesizedExpression(inner) || ts.isAsExpression(inner))) inner = (inner as ts.ParenthesizedExpression).expression;
        if (!e.asteriskToken || !inner || !ts.isCallExpression(inner) || inner.expression.getText() !== 'suspendOn') return { ir: trap('yield'), jt: T.O };
        // the call is waited for (suspends in place), not started on its own stack
        let arg = inner.arguments[0];
        while (ts.isParenthesizedExpression(arg)) arg = arg.expression;
        const v = ts.isCallExpression(arg) ? this.call(arg, want, false, true) : this.expr(arg, want);
        if (!this.fiberLocal || v.jt.k === 'V') return v;
        const vt = v.jt.k === 'N' ? T.O : v.jt;
        const vd = desc(vt);
        const key = external({ kind: 'static', module: 'jvm/object', symbol: 'ObjectOps', member: 'useFiber', params: ['D', vd], ret: vd, await: false });
        return { ir: { Invoke: { kind: 'Static', method: memberRef('$ext', key, `(D${vd})${vd}`), receiver: null, args: [this.localExpr(this.fiberLocal), conv(v, vt)], ret_ty: irType(jtOfDesc(vd)) } }, jt: jtOfDesc(vd) };
    }

    awaitExpr(e: ts.AwaitExpression, want: JT | undefined, discard: boolean): Lowered {
        let inner: ts.Expression = e.expression;
        while (ts.isParenthesizedExpression(inner) || ts.isAsExpression(inner)) inner = (inner as ts.ParenthesizedExpression).expression;
        if (ts.isCallExpression(inner) && !this.isUseFiber(inner)) return this.call(inner, want, discard, true);
        // awaiting a value (a monitor's `$wait` promise): suspend until it settles
        const v = this.expr(inner, want, discard);
        if (!isRef(v.jt)) return v;
        const key = external({ kind: 'static', module: '$glue', symbol: 'js', member: 'await', params: ['Ljava/lang/Object;'], ret: 'Ljava/lang/Object;', await: true });
        return { ir: { Invoke: { kind: 'Static', method: memberRef('$ext', key, '(Ljava/lang/Object;)Ljava/lang/Object;'), receiver: null, args: [v.ir], ret_ty: irType(T.O) } }, jt: T.O };
    }

    /**
     * `java.lang.reflect.Array.newInstance(type, n) as T[]`: a wasm array made here (the runtime's
     * would be a JS array). Every reference array is the same wasm type, so the cast's element type
     * stands in for the class; the class expression still runs, before the length.
     */
    reflectNewArray(e: ts.CallExpression, t: JT & { k: 'A' }): Lowered | null {
        if (!ts.isPropertyAccessExpression(e.expression) || e.expression.name.text !== 'newInstance' || e.arguments.length !== 2) return null;
        const decl = checker.getResolvedSignature(e)?.declaration;
        if (!decl || methodOwner(decl).id !== 'java/lang/reflect/Array#Array') return null;
        const cls = this.expr(e.arguments[0]);
        const pre = this.pre[this.pre.length - 1];
        if (pre && typeof cls.ir === 'object') pre.push({ Ir: { Expr: cls.ir } });
        return { ir: { NewArray: { elem: t.e, length: toInt32(this.expr(e.arguments[1], T.I)) } }, jt: t };
    }

    cast(inner: ts.Expression, type: ts.TypeNode, want?: JT): Lowered {
        const t = jtOfTypeNode(type);
        let core = inner;
        while (ts.isParenthesizedExpression(core)) core = core.expression;
        if (t?.k === 'A' && ts.isCallExpression(core)) {
            const made = this.reflectNewArray(core, t);
            if (made) return made;
        }
        // `native.call(...) as int`: the cast says what the native returns
        const v = this.expr(inner, ts.isCallExpression(core) && t && !isRef(t) && t.k !== 'V' ? t : want);
        if (!t || t.k === 'V' || t.k === 'O' || !isRef(t)) return v;
        if (t.k === 'R' && clientClasses.has(t.c) && !(v.jt.k === 'R' && v.jt.c === t.c)) {
            return { ir: { CheckCast: { expr: v.ir, target: irType(t) } }, jt: t };
        }
        if (t.k === 'A' && v.jt.k !== 'A') return { ir: { CheckCast: { expr: v.ir, target: irType(t) } }, jt: t };
        return { ir: v.ir, jt: v.jt.k === 'O' || v.jt.k === 'N' ? t : v.jt };
    }

    identifier(e: ts.Identifier): Lowered {
        if (e.text === 'undefined') return { ir: 'Null', jt: T.N };
        if (e.text === 'NaN') return { ir: D(NaN), jt: T.D };
        if (e.text === 'Infinity') return { ir: D(Infinity), jt: T.D };
        const sym = resolveSymbol(e);
        const l = sym && this.locals.get(sym);
        if (l) return { ir: this.localExpr(l), jt: l.jt };
        const sub = sym && this.paramSubst.get(sym);
        if (sub) return { ir: structuredClone(sub.ir), jt: sub.jt };
        // a module-level `const` of the client: its initializer, evaluated where it is used
        const vd = sym?.declarations?.[0];
        const pure = (x: ts.Expression): boolean =>
            ts.isNumericLiteral(x) || ts.isBigIntLiteral(x) || ts.isStringLiteral(x) || ts.isPropertyAccessExpression(x) ||
            (ts.isPrefixUnaryExpression(x) && pure(x.operand)) || (ts.isParenthesizedExpression(x) && pure(x.expression)) ||
            (ts.isCallExpression(x) && ['BigInt', 'Number'].includes(x.expression.getText()) && x.arguments.every(pure));
        if (vd && ts.isVariableDeclaration(vd) && vd.initializer && pure(vd.initializer) && isClientFile(vd.getSourceFile().fileName) && ts.isSourceFile(vd.parent.parent.parent) && (vd.parent.flags & ts.NodeFlags.Const) !== 0) {
            const declared = jtOfTypeNode(vd.type);
            const v = this.expr(vd.initializer, declared ?? undefined);
            return declared ? { ir: conv(v, declared), jt: declared } : v;
        }
        return { ir: trap(`identifier ${e.text}`), jt: T.O };
    }

    fieldOf(e: ts.PropertyAccessExpression): FieldInfo | null {
        const sym = resolveSymbol(e.name);
        const decl = sym?.declarations?.[0];
        if (decl && ts.isPropertyDeclaration(decl)) return fieldInfo(decl);
        // Runtime classes can declare instance fields directly on constructor parameters.
        if (decl && ts.isParameterPropertyDeclaration(decl, decl.parent)) {
            return { owner: classIdOf(decl.parent.parent), name: decl.name.text, jt: paramJT(decl), isStatic: false };
        }
        if (decl && (ts.isPropertySignature(decl) || ts.isGetAccessorDeclaration(decl) || ts.isSetAccessorDeclaration(decl))) {
            const parent = decl.parent;
            const owner = ts.isClassDeclaration(parent) || ts.isInterfaceDeclaration(parent) ? classIdOf(parent) : '$lib#?';
            const typeNode = ts.isSetAccessorDeclaration(decl) ? decl.parameters[0]?.type : (decl as ts.PropertySignature).type;
            if (clientClasses.has(owner)) {
                // a client accessor is a `$fin` field's: a field of the object's bag
                const fin = finFields(parent as ts.ClassDeclaration);
                if (!fin?.has(e.name.text)) return null;
                return { owner: finBagId(owner), name: e.name.text, jt: jtOfTypeNode(fin.get(e.name.text)) ?? T.O, isStatic: false, bag: owner };
            }
            const jt = jtOfTypeNode(typeNode) ?? jtOfType(checker.getTypeAtLocation(e));
            return { owner, name: e.name.text, jt, isStatic: !!decl.modifiers?.some((m) => m.kind === ts.SyntaxKind.StaticKeyword) };
        }
        return null;
    }

    propertyAccess(e: ts.PropertyAccessExpression): Lowered {
        const name = e.name.text;
        if (name === 'length') {
            const obj = this.expr(e.expression);
            if (obj.jt.k === 'A') return { ir: { ArrayLength: obj.ir }, jt: T.I };
            if (obj.jt.k === 'S') return { ir: jsString('length', [obj.ir]), jt: T.I };
            // a Java array of no known type, held as an Object: lazarus reads its length as
            // `(x as unknown as ArrayLike<unknown>).length` (742's Patch gain/pan curves). The
            // array's own length: the runtime's property read sees no length on a wasm array
            // (it read 0, and Patch decoded the rest of each such instrument from wrong bytes)
            const decl = resolveSymbol(e.name)?.declarations?.[0];
            if (decl && ts.isPropertySignature(decl) && ts.isInterfaceDeclaration(decl.parent) && decl.parent.name.text === 'ArrayLike' && decl.getSourceFile().isDeclarationFile) {
                return { ir: { ArrayLength: obj.ir }, jt: T.I };
            }
        }
        const constant = checker.getConstantValue(e);
        if (typeof constant === 'number') return { ir: I(constant), jt: T.I };
        // Math.PI, Math.E, ...: the JS global's constants
        if (ts.isIdentifier(e.expression) && e.expression.text === 'Math' && resolveSymbol(e.expression)?.declarations?.[0]?.getSourceFile().isDeclarationFile) {
            const v = (Math as unknown as Record<string, unknown>)[name];
            if (typeof v === 'number') return { ir: D(v), jt: T.D };
        }
        if (name === 'prototype') {
            // a runtime class's prototype (`Object.create(X.prototype)`, Java's `new` before `<init>`)
            const cdecl = classDeclOfSymbol(resolveSymbol(e.expression));
            const id = cdecl && classIdOf(cdecl);
            if (id && !isClientType(id)) {
                const [module, symbol] = splitId(id);
                const key = external({ kind: 'getstatic', module, symbol, member: 'prototype', params: [], ret: 'Ljava/lang/Object;', await: false });
                return { ir: { Invoke: { kind: 'Static', method: memberRef('$ext', key, '()Ljava/lang/Object;'), receiver: null, args: [], ret_ty: irType(T.O) } }, jt: T.O };
            }
        }
        const f = this.fieldOf(e);
        if (f) {
            if (ownField(f)) {
                if (f.isStatic) return { ir: { GetStatic: { field: memberRef(f.owner, f.name, desc(f.jt)), ty: irType(f.jt) } }, jt: f.jt };
                return { ir: { GetField: { field: memberRef(f.owner, f.name, desc(f.jt)), receiver: fieldRecv(f, this.expr(e.expression).ir), ty: irType(f.jt) } }, jt: f.jt };
            }
            const constant = runtimeConstant(e);
            if (constant) return constant;
            const [module, symbol] = splitId(f.owner);
            const jt = numericFromStd(f.jt);
            const key = external({ kind: f.isStatic ? 'getstatic' : 'getfield', module, symbol, member: f.name, params: [], ret: desc(jt), await: false });
            return {
                ir: { Invoke: { kind: f.isStatic ? 'Static' : 'Virtual', method: memberRef('$ext', key, `()${desc(jt)}`), receiver: f.isStatic ? null : this.expr(e.expression).ir, args: [], ret_ty: irType(jt) } },
                jt,
            };
        }
        return { ir: trap(`property ${e.getText().slice(0, 50)}`), jt: T.O };
    }

    stringPart(v: Lowered): unknown {
        switch (v.jt.k) {
            case 'S':
            case 'R':
            case 'O':
            case 'N':
            case 'A':
                return v.ir;
            case 'Z':
                return this.callExternalStatic('$glue', 'str', 'bool', [v], ['Z'], T.S);
            case 'I':
                return this.callExternalStatic('$glue', 'str', 'int', [v], ['I'], T.S);
            case 'U':
                return this.callExternalStatic('$glue', 'str', 'num', [{ ir: conv(v, T.D), jt: T.D }], ['D'], T.S);
            case 'J':
                return this.callExternalStatic('$glue', 'str', 'long', [v], ['J'], T.S);
            default:
                return this.callExternalStatic('$glue', 'str', 'num', [{ ir: conv(v, T.D), jt: T.D }], ['D'], T.S);
        }
    }

    binary(e: ts.BinaryExpression, want?: JT): Lowered {
        const k = e.operatorToken.kind;
        if (CMP[k] || k === ts.SyntaxKind.AmpersandAmpersandToken || k === ts.SyntaxKind.BarBarToken || k === ts.SyntaxKind.InstanceOfKeyword) {
            if (k === ts.SyntaxKind.BarBarToken || k === ts.SyntaxKind.AmpersandAmpersandToken) {
                const lt = this.expr(e.left);
                if (isRef(lt.jt)) return { ir: trap('|| / && on references'), jt: lt.jt };
            }
            return boolValue(this.cond(e));
        }
        if (k === ts.SyntaxKind.EqualsToken) return { ir: trap('assignment as a value'), jt: T.O };
        if (k === ts.SyntaxKind.CommaToken) {
            // `(initializeClass(C), C.f)`: static initializers run when the module starts
            let left = e.left;
            while (ts.isParenthesizedExpression(left)) left = left.expression;
            if (ts.isCallExpression(left) && ts.isIdentifier(left.expression) && left.expression.text === 'initializeClass' && this.runtimeHook(left, left.expression)) {
                return this.expr(e.right, want);
            }
            return { ir: trap('comma expression'), jt: T.O };
        }
        if (k === ts.SyntaxKind.QuestionQuestionToken) return { ir: trap('??'), jt: T.O };
        const op = ARITH[k];
        if (!op) return { ir: trap(`operator ${ts.SyntaxKind[k]}`), jt: T.O };
        // `x | 0` keeps an int an int (ToInt32 of anything else)
        if (op === '|' && ts.isNumericLiteral(e.right) && e.right.text === '0') {
            const v = this.expr(e.left);
            return { ir: toInt32(v), jt: T.I };
        }
        const l = this.expr(e.left, op === '+' || op === '-' || op === '*' || op === '/' || op === '%' ? want : undefined);
        const r = this.expr(e.right, isNumericHint(l.jt));
        return this.arithLowered(op, l, r, want);
    }

    arith(op: string, l: Lowered, r: Lowered, want?: JT): Lowered {
        return this.arithLowered(op, l, r, want);
    }

    arithLowered(op: string, l: Lowered, r: Lowered, want?: JT): Lowered {
        if (op === '+' && (l.jt.k === 'S' || r.jt.k === 'S')) {
            const parts: unknown[] = [];
            for (const p of [l, r]) {
                const ir = p.ir as { StringConcat?: unknown[] };
                if (p.jt.k === 'S' && ir.StringConcat) parts.push(...ir.StringConcat);
                else parts.push(this.stringPart(p));
            }
            return { ir: { StringConcat: parts }, jt: T.S };
        }
        switch (op) {
            case '|':
            case '&':
            case '^':
            case '<<':
            case '>>':
            case '>>>': {
                if (l.jt.k === 'J' || r.jt.k === 'J') {
                    // a long shifted by an int count (Java masks it to 6 bits, as i64 shifts do)
                    if (op === '<<' || op === '>>' || op === '>>>') {
                        const lop = op === '<<' ? 'LShl' : op === '>>' ? 'LShr' : 'LUShr';
                        return { ir: bin(lop, conv(l, T.J), conv(r, T.I), T.J), jt: T.J };
                    }
                    return { ir: bin({ '|': 'LOr', '&': 'LAnd', '^': 'LXor' }[op], conv(l, T.J), conv(r, T.J), T.J), jt: T.J };
                }
                const ops: Record<string, string> = { '|': 'IOr', '&': 'IAnd', '^': 'IXor', '<<': 'IShl', '>>': 'IShr', '>>>': 'IUShr' };
                return { ir: bin(ops[op], toInt32(l), toInt32(r), T.I), jt: op === '>>>' ? T.U : T.I };
            }
        }
        const k = numKind(l.jt, r.jt);
        if (k === 'J') {
            const ops: Record<string, string> = { '+': 'LAdd', '-': 'LSub', '*': 'LMul', '/': 'LDiv', '%': 'LRem' };
            return { ir: bin(ops[op], conv(l, T.J), conv(r, T.J), T.J), jt: T.J };
        }
        if (k === 'I' && op !== '/') {
            const ops: Record<string, string> = { '+': 'IAdd', '-': 'ISub', '*': 'IMul', '%': 'IRem' };
            return { ir: bin(ops[op], conv(l, T.I), conv(r, T.I), T.I), jt: T.I };
        }
        // JS arithmetic on doubles (floats too: Math.fround rounds the result back)
        const ops: Record<string, string> = { '+': 'DAdd', '-': 'DSub', '*': 'DMul', '/': 'DDiv', '%': 'DRem' };
        void want;
        return { ir: bin(ops[op], conv(l, T.D), conv(r, T.D), T.D), jt: T.D };
    }

    prefix(e: ts.PrefixUnaryExpression, want?: JT): Lowered {
        switch (e.operator) {
            case ts.SyntaxKind.MinusToken: {
                if (ts.isNumericLiteral(e.operand) || ts.isBigIntLiteral(e.operand)) {
                    const v = this.expr(e.operand, want);
                    const c = v.ir as Record<string, unknown>;
                    if ('IntConst' in c) return { ir: I(-(c.IntConst as number)), jt: T.I };
                    if ('LongConst' in c) return { ir: L(-BigInt((c.LongConst as string).slice(LONG_MARK.length))), jt: T.J };
                    if ('DoubleConst' in c) return { ir: D(-(c.DoubleConst as number)), jt: T.D };
                    if ('FloatConst' in c) return { ir: { FloatConst: -(c.FloatConst as number) }, jt: T.F };
                }
                const v = this.expr(e.operand, want);
                if (v.jt.k === 'J') return { ir: un('LNeg', v.ir, T.J), jt: T.J };
                if (intLike(v.jt)) return { ir: un('INeg', conv(v, T.I), T.I), jt: T.I };
                if (v.jt.k === 'F') return { ir: un('FNeg', v.ir, T.F), jt: T.F };
                return { ir: un('DNeg', conv(v, T.D), T.D), jt: T.D };
            }
            case ts.SyntaxKind.PlusToken:
                return this.expr(e.operand, want);
            case ts.SyntaxKind.TildeToken: {
                const v = this.expr(e.operand);
                if (v.jt.k === 'J') return { ir: bin('LXor', v.ir, L(-1n), T.J), jt: T.J };
                return { ir: bin('IXor', toInt32(v), I(-1), T.I), jt: T.I };
            }
            case ts.SyntaxKind.ExclamationToken:
                return boolValue(this.cond(e));
            case ts.SyntaxKind.PlusPlusToken:
            case ts.SyntaxKind.MinusMinusToken: {
                const delta = e.operator === ts.SyntaxKind.PlusPlusToken ? 1 : -1;
                const post = this.postInc(e.operand, delta);
                if (!post) return { ir: trap('prefix ++/-- as a value'), jt: T.I };
                return { ir: bin('IAdd', post, I(delta), T.I), jt: T.I };
            }
        }
        return { ir: trap(`prefix operator ${ts.SyntaxKind[e.operator]}`), jt: T.O };
    }

    postfix(e: ts.PostfixUnaryExpression): Lowered {
        const delta = e.operator === ts.SyntaxKind.PlusPlusToken ? 1 : -1;
        const post = this.postInc(e.operand, delta);
        if (!post) return { ir: trap('postfix ++/-- as a value'), jt: T.I };
        return { ir: post, jt: T.I };
    }

    /** `x++` as a value on an int local or field. */
    postInc(target: ts.Expression, delta: number): unknown | null {
        while (ts.isParenthesizedExpression(target) || ts.isNonNullExpression(target)) target = target.expression;
        if (ts.isIdentifier(target)) {
            const sym = resolveSymbol(target);
            const l = sym && this.locals.get(sym);
            if (l && intLike(l.jt)) return { PostIncLocal: { var: { slot: l.slot, bucket: 'Int' }, delta } };
        }
        if (ts.isPropertyAccessExpression(target)) {
            const f = this.fieldOf(target);
            if (f && intLike(f.jt) && ownField(f)) {
                const field = memberRef(f.owner, f.name, desc(f.jt));
                if (f.isStatic) return { PostIncStatic: { field, delta } };
                return { PostIncField: { receiver: fieldRecv(f, this.expr(target.expression).ir), field, delta } };
            }
        }
        return null;
    }

    /**
     * A cast to a runtime class or interface (`checkCast(x, Hashtable)`, `checkCastInterface(x,
     * Runnable)`): the glue tests the value as checkCast does, and throws its ClassCastException.
     */
    runtimeCast(v: Lowered, t: { k: 'R'; c: string }): Lowered {
        const [module, symbol] = splitId(t.c);
        const key = external({ kind: 'cast', module, symbol, member: '', params: ['Ljava/lang/Object;'], ret: 'Ljava/lang/Object;', await: false });
        const call = { Invoke: { kind: 'Static', method: memberRef('$ext', key, '(Ljava/lang/Object;)Ljava/lang/Object;'), receiver: null, args: [conv(v, T.O)], ret_ty: irType(T.O) } };
        return { ir: call, jt: t };
    }

    instanceOf(e: ts.BinaryExpression): unknown {
        const v = this.expr(e.left);
        const decl = classDeclOfSymbol(resolveSymbol(e.right));
        const name = e.right.getText();
        if (TYPED_ARRAYS[name]) return { InstanceOf: { expr: v.ir, target: irType({ k: 'A', e: TYPED_ARRAYS[name] }) } };
        if (!decl) return trap(`instanceof ${name}`);
        const id = classIdOf(decl);
        if (isClientType(id)) return { InstanceOf: { expr: v.ir, target: { Ref: id } } };
        const [module, symbol] = splitId(id);
        const key = external({ kind: 'instanceof', module, symbol, member: '', params: ['Ljava/lang/Object;'], ret: 'Z', await: false });
        return { Invoke: { kind: 'Static', method: memberRef('$ext', key, '(Ljava/lang/Object;)Z'), receiver: null, args: [v.ir], ret_ty: 'Int' } };
    }

    callExternalStatic(module: string, symbol: string, member: string, args: Lowered[], params: string[], ret: JT, awaited = false): unknown {
        const key = external({ kind: 'static', module, symbol, member, params, ret: desc(ret), await: awaited });
        return {
            Invoke: {
                kind: 'Static',
                method: memberRef('$ext', key, `(${params.join('')})${desc(ret)}`),
                receiver: null,
                args: args.map((a, i) => conv(a, jtOfDesc(params[i]))),
                ret_ty: irType(ret),
            },
        };
    }

    call(e: ts.CallExpression, want: JT | undefined, discard: boolean, awaited = false): Lowered {
        const callee = e.expression;
        // super(...) in a constructor
        if (callee.kind === ts.SyntaxKind.SuperKeyword) return { ir: this.superCtor(e), jt: T.V };
        if (ts.isPropertyAccessExpression(callee)) {
            const jni = this.jniCall(e, callee, want);
            if (jni) return jni;
            const intrinsic = this.intrinsic(e, callee, want);
            if (intrinsic) return intrinsic;
        } else if (ts.isIdentifier(callee)) {
            const native = this.nativeHook(e, callee);
            if (native) return native;
            const special = this.runtimeHook(e, callee);
            if (special) return special;
            const intrinsic = this.intrinsicFn(e, callee, want);
            if (intrinsic) return intrinsic;
        }
        if (ts.isCallExpression(e) && this.isUseFiber(e)) {
            // ObjectOps.useFiber(fiber, value) sets the fiber and returns the value: a call
            // typed by the value
            const f = conv(this.expr(e.arguments[0]), T.D);
            const v = this.expr(e.arguments[1], want);
            if (v.jt.k === 'V') return { ir: trap('useFiber of a void value as an expression'), jt: T.V };
            const vd = desc(v.jt.k === 'N' ? T.O : v.jt);
            const key = external({ kind: 'static', module: 'jvm/object', symbol: 'ObjectOps', member: 'useFiber', params: ['D', vd], ret: vd, await: false });
            return { ir: { Invoke: { kind: 'Static', method: memberRef('$ext', key, `(D${vd})${vd}`), receiver: null, args: [f, v.ir], ret_ty: irType(jtOfDesc(vd)) } }, jt: jtOfDesc(vd) };
        }
        const sig = checker.getResolvedSignature(e);
        const decl = sig?.declaration;
        if (!decl || !(ts.isMethodDeclaration(decl) || ts.isFunctionDeclaration(decl) || ts.isMethodSignature(decl) || ts.isPropertyAssignment(decl) || ts.isFunctionExpression(decl) || ts.isArrowFunction(decl))) {
            return { ir: trap(`call ${callee.getText().slice(0, 50)}`), jt: T.O };
        }
        let owner = methodOwner(decl);
        let memberName = (decl.name as ts.Identifier | undefined)?.text ?? '';
        // a method of a JS global (`Object.create`): a static of that global
        if (ts.isPropertyAccessExpression(callee) && ts.isIdentifier(callee.expression)) {
            const gd = resolveSymbol(callee.expression)?.declarations?.find(ts.isVariableDeclaration);
            if (gd && gd.getSourceFile().isDeclarationFile) owner = { id: `$lib#${callee.expression.text}`, objectLiteral: true };
        }
        // `Obj.f()` where `f` is a property of a const object (`{ f }` or `{ f: g }`) naming a module
        // function: JS reaches it through the object, and the function itself may not be exported
        // (std's `Comparable.compareToChecked`)
        if (ts.isPropertyAccessExpression(callee) && ts.isFunctionDeclaration(decl) && ts.isSourceFile(decl.parent)) {
            const prop = checker
                .getSymbolAtLocation(callee.name)
                ?.declarations?.find((d) => (ts.isShorthandPropertyAssignment(d) || ts.isPropertyAssignment(d)) && ts.isObjectLiteralExpression(d.parent));
            if (prop) {
                owner = methodOwner(prop);
                memberName = callee.name.text;
            }
        }
        // the glue imports a module function by name: it has to be exported
        if (ts.isFunctionDeclaration(decl) && ts.isSourceFile(decl.parent) && owner.id.endsWith('#') && isStdFile(decl.getSourceFile().fileName) && !hasMod(decl, ts.SyntaxKind.ExportKeyword)) {
            return { ir: trap(`call of ${memberName}, a function its module does not export`), jt: T.O };
        }
        const isStaticDecl = ts.isFunctionDeclaration(decl) || hasMod(decl, ts.SyntaxKind.StaticKeyword) || owner.objectLiteral;
        // a std method of a class the module carries itself (tools/wasm/runtime): the replacement's
        if (owner.id.startsWith('$wasm/') && isStdFile(decl.getSourceFile().fileName)) {
            return this.replacedCall(e, callee, owner.id, decl, isStaticDecl);
        }
        const sigAll = methodSig(decl as ts.SignatureDeclaration);
        const og = isClientType(owner.id) ? overloadGuard(decl) : null;
        if (og) {
            // the overload the first argument's type picks, as javac did (overloadGuard)
            const a0 = e.arguments[0] ? jtOfType(checker.getTypeAtLocation(e.arguments[0])) : T.O;
            if (a0.k === 'O' || (isRef(a0) && e.arguments.length !== 1)) return { ir: trap(`call of ${memberName}: neither overload takes ${e.arguments.map((a) => checker.typeToString(checker.getTypeAtLocation(a))).join(', ')}`), jt: sigAll.ret };
            sigAll.params = isRef(a0) ? [og.other] : og.num;
        }
        const ret = sigAll.ret;
        // a runtime function gets only the arguments given (an omitted optional one is
        // `undefined` there, which a `null` would not be); a client method gets every parameter
        const params = isClientType(owner.id) ? sigAll.params : sigAll.params.slice(0, Math.max(e.arguments.length, requiredParams(decl as ts.SignatureDeclaration)));
        // a runtime rest parameter (`...data: any[]`): each argument goes as itself
        const restAt = (decl as ts.SignatureDeclaration).parameters.findIndex((p) => !!p.dotDotDotToken);
        if (!isClientType(owner.id) && restAt >= 0) {
            const rest = sigAll.params[restAt];
            const elem = rest && rest.k === 'A' ? jtOfElem(rest.e) : T.O;
            params.length = restAt;
            for (let i = restAt; i < e.arguments.length; i++) params.push(elem);
        }
        const loweredArgs = e.arguments.map((a, i) => this.expr(a, params[i]));
        if (!isClientType(owner.id)) loweredArgs.forEach((a, i) => (params[i] = runtimeParam(params[i], a.jt, isStaticDecl ? undefined : owner.id)));
        const args = loweredArgs.map((a, i) => conv(a, params[i] ?? T.O));
        // missing optional arguments take their default (or zero/null)
        const declParams = (decl as ts.SignatureDeclaration).parameters;
        if (e.arguments.length < params.length) this.fillDefaults(decl as ts.SignatureDeclaration, args, params);
        const descriptor = '(' + params.map(desc).join('') + ')' + desc(ret);
        const receiver =
            isStaticDecl || !ts.isPropertyAccessExpression(callee)
                ? null
                : callee.expression.kind === ts.SyntaxKind.SuperKeyword
                  ? { This: this.classId }
                  : this.expr(callee.expression).ir;
        const isAsync = hasMod(decl, ts.SyntaxKind.AsyncKeyword);
        if (isClientType(owner.id)) {
            const name = (decl.name as ts.Identifier).text;
            if (clientInterfaces.has(owner.id) && !isStaticDecl) {
                return { ir: { Invoke: { kind: 'Interface', method: { ...memberRef(owner.id, name, descriptor), is_interface: true }, receiver, args, ret_ty: irType(ret) } }, jt: ret };
            }
            if (isAsync && !awaited) {
                // not awaited: TypeScript lets it run until its first await and goes on; start it
                // on its own stack
                exportsWanted.add(`${owner.id}.${name}${descriptor}`);
                const key = external({ kind: 'spawn', module: owner.id, symbol: isStaticDecl ? '' : 'this', member: name, params: params.map(desc), ret: desc(ret), await: false });
                return {
                    ir: { Invoke: { kind: isStaticDecl ? 'Static' : 'Virtual', method: memberRef('$ext', key, descriptor), receiver, args, ret_ty: 'Void' } },
                    jt: T.V,
                };
            }
            const isSuper = ts.isPropertyAccessExpression(callee) && callee.expression.kind === ts.SyntaxKind.SuperKeyword;
            const isPrivate = hasMod(decl, ts.SyntaxKind.PrivateKeyword) || name.startsWith('$init_');
            const kind = isStaticDecl ? 'Static' : isSuper || isPrivate ? 'Special' : 'Virtual';
            return { ir: { Invoke: { kind, method: memberRef(owner.id, name, descriptor), receiver: isSuper ? { This: this.classId } : receiver, args, ret_ty: irType(ret) } }, jt: ret };
        }
        // a runtime function or method
        const [module, symbol] = splitId(owner.id);
        const member = memberName;
        // String.length() / charAt(i): the engine's JS string builtins, inlined in the module
        if (owner.id === 'jvm/string#StringOps' && member === 'length' && args.length === 1) return { ir: jsString('length', args), jt: T.I };
        if (owner.id === 'jvm/string#StringOps' && member === 'charAt' && args.length === 2) return { ir: jsString('charCodeAt', [args[0], toInt32(loweredArgs[1])]), jt: T.I };
        const promise = returnsPromise(decl as ts.SignatureDeclaration);
        // not awaited, a call that may return a promise gives the raw value (the promise or not)
        const rjt = promise && !awaited ? (discard ? T.V : T.O) : numericFromStd(ret);
        // `super.m()` runs the runtime class's own method on the stand-in, not its override
        const isSuper = ts.isPropertyAccessExpression(callee) && callee.expression.kind === ts.SyntaxKind.SuperKeyword;
        const key = external({
            kind: isStaticDecl ? 'static' : isSuper ? 'super' : 'virtual',
            module,
            symbol,
            member,
            params: params.map(desc),
            ret: desc(rjt),
            // awaited, a result typed unknown (Method.invoke of an async method) may be a promise too
            await: awaited && (promise || ret.k === 'O'),
        });
        void discard;
        return {
            ir: {
                Invoke: {
                    kind: isStaticDecl ? 'Static' : 'Virtual',
                    method: memberRef('$ext', key, descriptor.replace(/\)[^)]*$/, ')' + desc(rjt))),
                    receiver: isSuper ? { This: this.classId } : receiver,
                    args,
                    ret_ty: irType(rjt),
                },
            },
            jt: rjt,
        };
    }

    /**
     * A call of std's `name` on a class the module carries itself (tools/wasm/runtime/<path>.ts): the
     * replacement's method of that name, or that name and a `$` suffix (one per std overload), that
     * takes as many arguments, of kinds the arguments have (a number, an array, an object).
     */
    replacedCall(e: ts.CallExpression, callee: ts.Expression, ownerId: string, stdDecl: ts.Declaration, isStatic: boolean): Lowered {
        const name = ((stdDecl as ts.MethodDeclaration).name as ts.Identifier).text;
        const argJts = e.arguments.map((a) => jtOfType(checker.getTypeAtLocation(a)));
        const kindOf = (t: JT) => (t.k === 'A' ? 'A' : isRef(t) ? 'R' : 'N');
        const fits = (p: JT, a: JT) => p.k === 'O' || kindOf(p) === kindOf(a) || (p.k === 'A' && a.k === 'N');
        const found: Array<{ decl: ts.MethodDeclaration; owner: string }> = [];
        for (let id: string | null = ownerId; id && clientClasses.has(id); ) {
            const cls: ts.ClassDeclaration = clientClasses.get(id)!;
            for (const mem of cls.members) {
                if (!ts.isMethodDeclaration(mem) || !ts.isIdentifier(mem.name)) continue;
                const n = mem.name.text;
                if ((n !== name && !n.startsWith(name + '$')) || mem.parameters.length !== e.arguments.length) continue;
                if (hasMod(mem, ts.SyntaxKind.StaticKeyword) !== isStatic) continue;
                if (mem.parameters.every((p, i) => fits(paramJT(p), argJts[i]))) found.push({ decl: mem, owner: id });
            }
            if (found.length) break;
            id = superClassDecl(cls)?.id ?? null;
        }
        // A bare null selects the array overload in std's Buffer.put dispatch.
        if (found.length > 1 && argJts[0]?.k === 'N') {
            const array = found.find(({ decl }) => paramJT(decl.parameters[0]).k === 'A');
            if (array) found.splice(0, found.length, array);
        }
        if (found.length !== 1) {
            return { ir: trap(`${found.length ? 'ambiguous' : 'no'} ${ownerId}.${name} for ${e.arguments.length} arguments`), jt: T.O };
        }
        const { decl, owner } = found[0];
        const sig = methodSig(decl);
        const args = e.arguments.map((a, i) => conv(this.expr(a, sig.params[i]), sig.params[i]));
        const mname = (decl.name as ts.Identifier).text;
        const method = memberRef(owner, mname, sig.descriptor);
        if (isStatic) return { ir: { Invoke: { kind: 'Static', method, receiver: null, args, ret_ty: irType(sig.ret) } }, jt: sig.ret };
        const receiver = this.expr((callee as ts.PropertyAccessExpression).expression).ir;
        const kind = hasMod(decl, ts.SyntaxKind.PrivateKeyword) ? 'Special' : 'Virtual';
        return { ir: { Invoke: { kind, method, receiver, args, ret_ty: irType(sig.ret) } }, jt: sig.ret };
    }

    /**
     * `$jni_x.call(self, ...args)`, `$jni_x` being `new JniMethod(owner, name, descriptor)`: a call
     * of the native through the JNI bridge (glue.ts). Each argument goes as the TypeScript holds it;
     * the result has the type the caller casts it to (`want`), else its descriptor's.
     */
    jniCall(e: ts.CallExpression, callee: ts.PropertyAccessExpression, want?: JT): Lowered | null {
        if (callee.name.text !== 'call' || !ts.isIdentifier(callee.expression)) return null;
        const vd = resolveSymbol(callee.expression)?.declarations?.[0];
        if (!vd || !ts.isVariableDeclaration(vd) || !vd.initializer || !ts.isNewExpression(vd.initializer)) return null;
        if (vd.initializer.expression.getText() !== 'JniMethod') return null;
        const [owner, name, descriptor] = (vd.initializer.arguments ?? []).map((a) => (ts.isStringLiteral(a) ? a.text : ''));
        const [selfArg, ...rest] = e.arguments;
        const isStatic = selfArg.kind !== ts.SyntaxKind.ThisKeyword;
        // JNI GetDirectBufferAddress of a buffer the module carries itself (tools/wasm/runtime/java/nio):
        // its native address, read in the module (a JS native would see no java.nio buffer)
        if (owner === 'jaclib/memory/DirectBufferHelper' && name === 'getDirectBufferAddress' && rest.length === 1 && clientClasses.has('$wasm/java/nio/Buffer')) {
            const buf = this.expr(rest[0]);
            const addr = { Invoke: { kind: 'Virtual', method: memberRef('$wasm/java/nio/Buffer', 'directAddress', '()I'), receiver: conv(buf, { k: 'R', c: '$wasm/java/nio/Buffer' }), args: [], ret_ty: 'Int' } };
            return { ir: bin('LAnd', un('I2L', addr, T.J), L(0xffffffffn), T.J), jt: T.J };
        }
        // jaclib's per-value Stream natives (called for each float of vertex data): instructions
        if (owner === 'jaclib/memory/Stream' && name === 'floatToRawIntBits' && rest.length === 1) {
            const v = conv(this.expr(rest[0], T.F), T.F);
            return { ir: { Invoke: { kind: 'Static', method: memberRef('java/lang/Float', 'floatToRawIntBits', '(F)I'), receiver: null, args: [v], ret_ty: 'Int' } }, jt: T.I };
        }
        if (owner === 'jaclib/memory/Stream' && name === 'getLSB' && rest.length === 1) {
            // the byte at the lowest address: wasm (and every browser) is little-endian
            const v = toInt32(this.expr(rest[0], T.I));
            return { ir: bin('IShr', bin('IShl', v, I(24), T.I), I(24), T.I), jt: T.I };
        }
        const jvmParams = jvmParamDescs(descriptor);
        const args = rest.map((a, i) => this.expr(a, jtOfDesc(jvmParams[i] ?? 'L')));
        const pds = args.map((a, i) => jniArgDesc(a.jt, jvmParams[i] ?? 'Ljava/lang/Object;'));
        const jret = descriptor.slice(descriptor.indexOf(')') + 1);
        let ret: JT = want && !isRef(want) && want.k !== 'V' ? want : jniRet(jret);
        if (jret === 'V') ret = T.V;
        const key = external({ kind: isStatic ? 'jnistatic' : 'jni', module: isStatic ? (clientClassOf(selfArg) ?? '') : '', symbol: owner, member: name + descriptor, params: pds, ret: desc(ret), await: false });
        return {
            ir: {
                Invoke: {
                    kind: isStatic ? 'Static' : 'Virtual',
                    method: memberRef('$ext', key, `(${pds.join('')})${desc(ret)}`),
                    receiver: isStatic ? null : { This: this.classId },
                    args: args.map((a, i) => conv(a, jtOfDesc(pds[i]))),
                    ret_ty: irType(ret),
                },
            },
            jt: ret,
        };
    }

    /**
     * tools/wasm/runtime/$native.ts (the module's own runtime classes): native memory loads and
     * stores, its allocator, and float bit casts, as instructions (`$native`, the backend's
     * java.lang.Float / Double intrinsics), no call out.
     */
    nativeHook(e: ts.CallExpression, callee: ts.Identifier): Lowered | null {
        const decl = resolveSymbol(callee)?.declarations?.[0];
        if (!decl || !ts.isFunctionDeclaration(decl) || relModule(decl.getSourceFile().fileName) !== '$wasm/$native') return null;
        const sig = methodSig(decl);
        const args = e.arguments.map((x, i) => conv(this.expr(x, sig.params[i]), sig.params[i]));
        const bits: Record<string, [string, string, string]> = {
            float_bits: ['java/lang/Float', 'floatToRawIntBits', '(F)I'],
            bits_float: ['java/lang/Float', 'intBitsToFloat', '(I)F'],
            double_bits: ['java/lang/Double', 'doubleToRawLongBits', '(D)J'],
            bits_double: ['java/lang/Double', 'longBitsToDouble', '(J)D'],
        };
        const name = callee.text;
        const method = bits[name] ? memberRef(...bits[name])
            : name.startsWith('copy_array_') ? memberRef('$arr', 'copy', sig.descriptor)
            : memberRef('$native', name, sig.descriptor);
        return { ir: { Invoke: { kind: 'Static', method, receiver: null, args, ret_ty: irType(sig.ret) } }, jt: sig.ret };
    }

    /** Runtime functions the module handles itself: `deferNativeInit`, `initializeClass`. */
    runtimeHook(e: ts.CallExpression, callee: ts.Identifier): Lowered | null {
        const file = resolveSymbol(callee)?.declarations?.[0]?.getSourceFile().fileName;
        if (!file || !isStdFile(file)) return null;
        if (callee.text === 'runWithSuspension') return this.expr(e.arguments[0]);
        if ((callee.text === 'weakRefTo' || callee.text === 'derefWeak') && e.arguments.length === 1) {
            // java.lang.ref.SoftReference's helpers: a WeakRef made or read by an import taking the
            // module's reference itself
            const v = this.expr(e.arguments[0]);
            const method = memberRef('$weak', callee.text === 'weakRefTo' ? 'new' : 'deref', '(Ljava/lang/Object;)Ljava/lang/Object;');
            return { ir: { Invoke: { kind: 'Static', method, receiver: null, args: [conv(v, T.O)], ret_ty: irType(T.O) } }, jt: T.O };
        }
        if (callee.text === 'markInterfaces') {
            // interface tests are type tests on the implementing classes here (glue.ts marks the mirrors)
            return { ir: 'Null', jt: T.V };
        }
        if (callee.text === 'initializeClass') {
            // static initializers run when the module starts (lazarus-wasm orders them)
            return { ir: 'Null', jt: T.V };
        }
        if (callee.text === 'deferClassInitialization') {
            // a lazily run static initializer: runs with the others when the module starts
            const fn = e.arguments[1];
            if (!fn) return { ir: 'Null', jt: T.V };
            if (!(ts.isArrowFunction(fn) || ts.isFunctionExpression(fn))) return null;
            const name = `$clinit${syntheticCount++}`;
            const body = fn.body;
            syntheticMethods.push(
                lowerMethod(this.cls, this.classId, null, { name, isStatic: true, params: [], ret: T.V, body: (m) => (ts.isBlock(body) ? m.block(body.statements) : m.exprStmt(body)) }),
            );
            return { ir: { Invoke: { kind: 'Static', method: memberRef(this.classId, name, '()V'), receiver: null, args: [], ret_ty: 'Void' } }, jt: T.V };
        }
        if (callee.text === 'deferNativeInit') {
            // the initializer becomes a static method the glue runs before the classes' first native
            const [ownersArg, fn] = e.arguments;
            if (!ts.isArrayLiteralExpression(ownersArg) || !fn || !(ts.isArrowFunction(fn) || ts.isFunctionExpression(fn))) return null;
            const owners = ownersArg.elements.map((x) => (ts.isStringLiteral(x) ? x.text : ''));
            const name = `$defer${syntheticCount++}`;
            const body = fn.body;
            syntheticMethods.push(
                lowerMethod(this.cls, this.classId, null, {
                    name,
                    isStatic: true,
                    params: [],
                    ret: T.V,
                    body: (m) => (ts.isBlock(body) ? m.block(body.statements) : m.exprStmt(body)),
                }),
            );
            const exp = `${this.classId}.${name}()V`;
            exportsWanted.add(exp);
            const str = (s: string): Lowered => ({ ir: { StringConst: s }, jt: T.S });
            return { ir: this.callExternalStatic('$glue', 'jni', 'defer', [str(owners.join(',')), str(exp)], ['Ljava/lang/String;', 'Ljava/lang/String;'], T.V), jt: T.V };
        }
        return null;
    }

    /** Parameters of a callee bound to the arguments given, while its defaults are lowered. */
    paramSubst = new Map<ts.Symbol, Lowered>();

    /**
     * Appends the defaults of the parameters a call leaves out (zero or null without one). A
     * default may name an earlier parameter (`arg1: int = arg0`, a Java `this(arg0, arg0)`): it
     * reads the argument given for it, kept in a temporary unless it is a constant or a local.
     */
    fillDefaults(sd: ts.SignatureDeclaration, args: unknown[], params: JT[]): void {
        const given = args.length;
        const saved = this.paramSubst;
        this.paramSubst = new Map(saved);
        const simple = (ir: unknown) => typeof ir === 'string' || ['IntConst', 'LongConst', 'DoubleConst', 'FloatConst', 'StringConst', 'Local', 'This'].some((k) => k in (ir as object));
        for (let k = 0; k < given && k < sd.parameters.length; k++) {
            const sym = checker.getSymbolAtLocation(sd.parameters[k].name);
            if (!sym) continue;
            let ir = args[k];
            const pre = this.pre[this.pre.length - 1];
            if (!simple(ir) && pre) {
                const t = this.temp(params[k]);
                pre.push(this.assignLocal(t, ir));
                ir = this.localExpr(t);
                args[k] = ir;
            }
            this.paramSubst.set(sym, { ir, jt: params[k] });
        }
        for (let i = given; i < params.length; i++) {
            const p = params[i];
            const init = sd.parameters[i]?.initializer;
            args.push(init ? conv(this.expr(init, p), p) : p.k === 'J' ? L(0n) : intLike(p) ? I(0) : p.k === 'D' ? D(0) : p.k === 'F' ? { FloatConst: 0 } : 'Null');
        }
        this.paramSubst = saved;
    }

    superCtor(e: ts.CallExpression): unknown {
        const sup = superClassDecl(this.cls);
        if (!sup) return trap('super() without a superclass');
        if (clientClasses.has(sup.id)) {
            const d = ctorDescFor(sup.decl as ts.ClassDeclaration, e);
            const sig = checker.getResolvedSignature(e);
            const params = sig?.declaration && ts.isConstructorDeclaration(sig.declaration) ? methodSig(sig.declaration).params : [];
            const args = e.arguments.map((a, i) => conv(this.expr(a, params[i]), params[i] ?? T.O));
            return { Invoke: { kind: 'Special', method: memberRef(sup.id, '<init>', d), receiver: { This: this.classId }, args, ret_ty: 'Void' } };
        }
        // a runtime superclass: glue.ts makes the runtime object that stands in for this one
        const [module, symbol] = splitId(sup.id);
        const sig = checker.getResolvedSignature(e);
        const params = sig?.declaration && (ts.isConstructorDeclaration(sig.declaration) || ts.isConstructSignatureDeclaration(sig.declaration)) ? methodSig(sig.declaration).params : e.arguments.map(() => T.O);
        const key = external({ kind: 'super', module, symbol, member: '<init>', params: params.map(desc), ret: 'V', await: false });
        const args = e.arguments.map((a, i) => conv(this.expr(a, params[i]), params[i] ?? T.O));
        return { Invoke: { kind: 'Special', method: memberRef('$ext', key, `(${params.map(desc).join('')})V`), receiver: { This: this.classId }, args, ret_ty: 'Void' } };
    }

    newExpr(e: ts.NewExpression): Lowered {
        const name = e.expression.getText();
        const args = e.arguments ?? ts.factory.createNodeArray();
        if (TYPED_ARRAYS[name]) {
            const elem = TYPED_ARRAYS[name];
            const a0 = args[0];
            if (a0 && ts.isArrayLiteralExpression(a0)) {
                const et = jtOfElem(elem);
                return { ir: { ArrayInit: { elem, elements: a0.elements.map((x) => conv(this.expr(x, et), et)) } }, jt: { k: 'A', e: elem } };
            }
            return { ir: { NewArray: { elem, length: toInt32(this.expr(a0, T.I)) } }, jt: { k: 'A', e: elem } };
        }
        if (name === 'Array') {
            const t = jtOfType(checker.getTypeAtLocation(e));
            const elem = t.k === 'A' ? t.e : { Ref: 'java/lang/Object' };
            return { ir: { NewArray: { elem, length: toInt32(this.expr(args[0], T.I)) } }, jt: { k: 'A', e: elem } };
        }
        const decl = classDeclOfSymbol(resolveSymbol(e.expression));
        if (!decl) return { ir: trap(`new ${name}`), jt: T.O };
        const id = classIdOf(decl);
        const sig = checker.getResolvedSignature(e);
        const sdecl = sig?.declaration;
        const allParams = sdecl && (ts.isConstructorDeclaration(sdecl) || ts.isConstructSignatureDeclaration(sdecl)) ? methodSig(sdecl).params : args.map(() => T.O);
        // a runtime class's constructor sees only the arguments given (it may dispatch on how many)
        const params = clientClasses.has(id) ? allParams : allParams.slice(0, args.length);
        const argsJt = args.map((a, i) => this.expr(a, params[i]));
        if (!clientClasses.has(id)) argsJt.forEach((a, i) => (params[i] = runtimeParam(params[i], a.jt, id)));
        const lowered = argsJt.map((a, i) => conv(a, params[i] ?? T.O));
        if (sdecl && ts.isConstructorDeclaration(sdecl) && clientClasses.has(id)) {
            if (args.length < params.length) this.fillDefaults(sdecl, lowered, params);
        }
        if (clientClasses.has(id)) {
            return { ir: { NewObject: { class: id, ctor_desc: ctorDescFor(decl as ts.ClassDeclaration, e), args: lowered } }, jt: { k: 'R', c: id } };
        }
        const [module, symbol] = splitId(id);
        const key = external({ kind: 'new', module, symbol, member: '<init>', params: params.map(desc), ret: `L${id};`, await: false });
        return { ir: { NewExternal: { class: id, ctor_desc: key, args: lowered } }, jt: { k: 'R', c: id } };
    }

    /** Runtime helpers that are really operators: `arrayAtI32`, `intDivide`, `Math.imul`, ... */
    intrinsicFn(e: ts.CallExpression, callee: ts.Identifier, want?: JT): Lowered | null {
        const sym = resolveSymbol(callee);
        const file = sym?.declarations?.[0]?.getSourceFile().fileName;
        const n = callee.text;
        if (n === 'BigInt' && (!file || !isClientFile(file))) {
            const v = this.expr(e.arguments[0]);
            return { ir: conv(v, T.J), jt: T.J };
        }
        if (n === 'Number' && (!file || !isClientFile(file))) {
            const a = e.arguments[0];
            // Number(BigInt.asIntN(32, x)): an int
            if (ts.isCallExpression(a) && a.expression.getText() === 'BigInt.asIntN' && a.arguments[0].getText() === '32') {
                return { ir: un('L2I', conv(this.expr(a.arguments[1]), T.J), T.I), jt: T.I };
            }
            const v = this.expr(a);
            return { ir: conv(v, T.D), jt: T.D };
        }
        if (n === 'String' && (!file || !isClientFile(file))) {
            const v = this.expr(e.arguments[0]);
            if (v.jt.k === 'S') return { ir: this.callExternalStatic('$glue', 'str', 'ofString', [v], ['Ljava/lang/Object;'], T.S), jt: T.S };
            return { ir: { StringConcat: [this.stringPart(v)] }, jt: T.S };
        }
        if (!file || !isStdFile(file)) return null;
        const a = (i: number, t?: JT) => this.expr(e.arguments[i], t);
        const arrAt = (elem: Elem): Lowered => {
            const arr = a(0);
            const el = arr.jt.k === 'A' ? arr.jt.e : elem;
            return { ir: { ArrayLoad: { elem: el, array: arr.ir, index: toInt32(a(1, T.I)) } }, jt: jtOfElem(el) };
        };
        const arrPut = (elem: Elem): Lowered => {
            const arr = a(0);
            const el = arr.jt.k === 'A' ? arr.jt.e : elem;
            const et = jtOfElem(el);
            return { ir: { $stmt: { ArrayStore: { elem: el, array: arr.ir, index: toInt32(a(1, T.I)), value: conv(a(2, et), et) } } }, jt: T.V };
        };
        switch (n) {
            case 'arrayAtI32':
                return arrAt('Int');
            case 'arrayAtI8':
                return arrAt('Byte');
            case 'arrayAtI16':
                return arrAt('Short');
            case 'arrayAtU16':
                return arrAt('Char');
            case 'arrayAtBool':
                return arrAt('Boolean');
            case 'arrayAtB64':
                return arrAt('Long');
            case 'arrayAtF32':
                return arrAt('Float');
            case 'arrayAtF64':
                return arrAt('Double');
            case 'arrayAtObj':
                return arrAt({ Ref: 'java/lang/Object' });
            case 'arrayPutI32':
                return arrPut('Int');
            case 'arrayPutI8':
                return arrPut('Byte');
            case 'arrayPutI16':
                return arrPut('Short');
            case 'arrayPutU16':
                return arrPut('Char');
            case 'arrayPutBool':
                return arrPut('Boolean');
            case 'arrayPutB64':
                return arrPut('Long');
            case 'arrayPutF32':
                return arrPut('Float');
            case 'arrayPutF64':
                return arrPut('Double');
            case 'arrayPutObj':
                return arrPut({ Ref: 'java/lang/Object' });
            case 'intDivide':
                return { ir: bin('IDiv', toInt32(a(0, T.I)), toInt32(a(1, T.I)), T.I), jt: T.I };
            case 'intRemainder':
                return { ir: bin('IRem', toInt32(a(0, T.I)), toInt32(a(1, T.I)), T.I), jt: T.I };
            case 'longDivide':
                return { ir: bin('LDiv', conv(a(0), T.J), conv(a(1), T.J), T.J), jt: T.J };
            case 'longRemainder':
                return { ir: bin('LRem', conv(a(0), T.J), conv(a(1), T.J), T.J), jt: T.J };
            case 'longUshr':
                return { ir: bin('LUShr', conv(a(0), T.J), toInt32(a(1, T.I)), T.J), jt: T.J };
            case 'longCompare':
                return { ir: bin('LCmp', conv(a(0), T.J), conv(a(1), T.J), T.I), jt: T.I };
            case 'floatCompareL':
            case 'floatCompareG':
                return { ir: bin(n === 'floatCompareL' ? 'DCmpL' : 'DCmpG', conv(a(0), T.D), conv(a(1), T.D), T.I), jt: T.I };
            case 'doubleToInt':
                return { ir: un('D2I', conv(a(0), T.D), T.I), jt: T.I };
            case 'doubleToLong':
                return { ir: un('D2L', conv(a(0), T.D), T.J), jt: T.J };
            case 'checkCast': {
                const v = a(0);
                // to a primitive array (`checkCast(x, Int32Array)`): a wasm array cast
                const typed = TYPED_ARRAYS[e.arguments[1].getText()];
                if (typed) {
                    const t: JT = { k: 'A', e: typed };
                    if (v.jt.k === 'A' && v.jt.e === typed) return v;
                    return { ir: { CheckCast: { expr: v.ir, target: irType(t) } }, jt: t };
                }
                const cdecl = classDeclOfSymbol(resolveSymbol(e.arguments[1]));
                if (!cdecl) return v;
                const t: JT = { k: 'R', c: classIdOf(cdecl) };
                if (!clientClasses.has(t.c)) return this.runtimeCast(v, t);
                return { ir: { CheckCast: { expr: v.ir, target: irType(t) } }, jt: t };
            }
            case 'checkCastString':
                return { ir: { CheckCast: { expr: a(0).ir, target: { Ref: 'java/lang/String' } } }, jt: T.S };
            case 'checkCastInterface': {
                const v = a(0);
                const idecl = classDeclOfSymbol(resolveSymbol(e.arguments[1]));
                if (!idecl) return v;
                const t: JT = { k: 'R', c: classIdOf(idecl) };
                if (!isClientType(t.c)) return this.runtimeCast(v, t);
                return { ir: { CheckCast: { expr: v.ir, target: irType(t) } }, jt: t };
            }
            case 'requireNonNull': {
                // An explicit check must still throw when the caller discards its result.
                const v = a(0, want);
                const method = memberRef('java/util/Objects', 'requireNonNull', '(Ljava/lang/Object;)Ljava/lang/Object;');
                return { ir: { Invoke: { kind: 'Static', method, receiver: null, args: [v.ir], ret_ty: irType(v.jt) } }, jt: v.jt };
            }
            case 'newMultiArray': {
                const dims = e.arguments[0];
                const kind = checker.getConstantValue(e.arguments[1] as ts.PropertyAccessExpression);
                const leaves: Elem[] = ['Boolean', 'Byte', 'Short', 'Char', 'Int', 'Long', 'Float', 'Double', { Ref: 'java/lang/Object' }];
                let leaf: Elem = typeof kind === 'number' ? leaves[kind] : 'Int';
                if (leaf && typeof leaf === 'object') {
                    const t = jtOfType(checker.getContextualType(e) ?? checker.getTypeAtLocation(e));
                    let inner = t;
                    for (let i = 0; ts.isArrayLiteralExpression(dims) && i < dims.elements.length && inner.k === 'A'; i++) inner = jtOfElem(inner.e);
                    leaf = elemOf(inner);
                }
                if (!ts.isArrayLiteralExpression(dims)) return { ir: trap('newMultiArray with computed dims'), jt: T.O };
                let elem: Elem = leaf;
                for (let i = 1; i < dims.elements.length; i++) elem = { Array: elem };
                return {
                    ir: { MultiANewArray: { elem, dims: dims.elements.map((d) => toInt32(this.expr(d, T.I))) } },
                    jt: { k: 'A', e: elem },
                };
            }
        }
        return null;
    }

    intrinsic(e: ts.CallExpression, callee: ts.PropertyAccessExpression, want?: JT): Lowered | null {
        const obj = callee.expression.getText();
        const m = callee.name.text;
        const a = (i: number, t?: JT) => this.expr(e.arguments[i], t);
        // sun.misc.Unsafe's scalar accesses: loads and stores on native memory in the module (memory
        // 0, the runtime's), not a call per vertex value. The address (a long, or a number the
        // decompiler keeps as one) becomes the 32-bit memory offset; the Unsafe is null-checked.
        if (['putByte', 'putShort', 'putInt', 'putFloat', 'getInt'].includes(m)) {
            const decl = checker.getResolvedSignature(e)?.declaration;
            if (decl && methodOwner(decl).id === 'sun/misc/Unsafe#Unsafe' && e.arguments.length === (m === 'getInt' ? 1 : 2)) {
                const unsafe = this.expr(callee.expression);
                const at = a(0);
                const addr = at.jt.k === 'J' ? un('L2I', at.ir, T.I) : intLike(at.jt) ? toInt32(at) : un('L2I', un('D2L', conv(at, T.D), T.J), T.I);
                const args: unknown[] = [unsafe.ir, addr];
                let d = 'Ljava/lang/Object;I';
                if (m === 'putFloat') {
                    args.push(conv(a(1, T.F), T.F));
                    d += 'F';
                } else if (m !== 'getInt') {
                    args.push(toInt32(a(1, T.I)));
                    d += 'I';
                }
                const ret: JT = m === 'getInt' ? T.I : T.V;
                return { ir: { Invoke: { kind: 'Static', method: memberRef('$native', m, `(${d})${desc(ret)}`), receiver: null, args, ret_ty: irType(ret) } }, jt: ret };
            }
        }
        // Arrays.sortBy(a, cmp, C.prototype.m, accepts) (a typed bridge target): Arrays.sort(a, cmp),
        // what sortBy falls back to; the comparator's mirror answers compare()
        if (m === 'sortBy' && e.arguments.length === 4 && isStdClassRef(callee.expression, 'Arrays')) {
            return { ir: this.callExternalStatic('java/util/Arrays', 'Arrays', 'sort', [a(0), a(1)], ['[Ljava/lang/Object;', 'Ljava/lang/Object;'], T.V), jt: T.V };
        }
        // System.arraycopy: array.copy in the module (the runtime's would copy both whole arrays out
        // to JS and back on every call). It finds the arrays' kind when it runs, so one typed only
        // as an Object goes there too: the runtime's sees that as no array at all (rs2 669-672 keep
        // every object's fields in an Object[], so their arrays are Objects).
        if (m === 'arraycopy' && e.arguments.length === 5) {
            const decl = checker.getResolvedSignature(e)?.declaration;
            if (decl && methodOwner(decl).id === 'java/lang/System#System') {
                const args = [a(0).ir, toInt32(a(1, T.I)), a(2).ir, toInt32(a(3, T.I)), toInt32(a(4, T.I))];
                return { ir: { Invoke: { kind: 'Static', method: memberRef('java/lang/System', 'arraycopy', '(Ljava/lang/Object;ILjava/lang/Object;II)V'), receiver: null, args, ret_ty: 'Void' } }, jt: T.V };
            }
        }
        // System.currentTimeMillis() / nanoTime(): the clock read as a JS number and made a long
        // in wasm (the runtime's versions build a BigInt per call, and clients call them per draw)
        if ((m === 'currentTimeMillis' || m === 'nanoTime') && e.arguments.length === 0) {
            const decl = checker.getResolvedSignature(e)?.declaration;
            if (decl && methodOwner(decl).id === 'java/lang/System#System') {
                return { ir: { Invoke: { kind: 'Static', method: memberRef('java/lang/System', m, '()J'), receiver: null, args: [], ret_ty: 'Long' } }, jt: T.J };
            }
        }
        // java.lang.Float / Double bit reinterpretations: one instruction each, no call out (530's
        // HD renderer writes every vertex float through floatToRawIntBits). floatToIntBits and
        // doubleToLongBits, which collapse NaNs, stay the runtime's.
        // (a Map: an object literal would also answer Object.prototype's toString and valueOf)
        const bitCast = new Map<string, [string, JT, JT]>([
            ['floatToRawIntBits', ['(F)I', T.F, T.I]],
            ['intBitsToFloat', ['(I)F', T.I, T.F]],
            ['doubleToRawLongBits', ['(D)J', T.D, T.J]],
            ['longBitsToDouble', ['(J)D', T.J, T.D]],
        ]).get(m);
        if (bitCast && e.arguments.length === 1) {
            const decl = checker.getResolvedSignature(e)?.declaration;
            const owner = decl ? methodOwner(decl).id : '';
            const cls = m === 'floatToRawIntBits' || m === 'intBitsToFloat' ? 'java/lang/Float' : 'java/lang/Double';
            if (owner === `${cls}#${cls.split('/').pop()}`) {
                const [d, from, to] = bitCast;
                const arg = from.k === 'I' ? toInt32(a(0, T.I)) : conv(a(0, from), from);
                return { ir: { Invoke: { kind: 'Static', method: memberRef(cls, m, d), receiver: null, args: [arg], ret_ty: irType(to) } }, jt: to };
            }
        }
        // Array.isArray(x): Java's `instanceof Object[]` (the decompiler's test for an object array),
        // which a wasm array of references is; a primitive array is a typed array to TypeScript
        if (obj === 'Array' && m === 'isArray' && e.arguments.length === 1) {
            return { ir: { InstanceOf: { expr: a(0).ir, target: irType({ k: 'A', e: { Ref: 'java/lang/Object' } }) } }, jt: T.Z };
        }
        if (obj === 'Math') {
            switch (m) {
                case 'imul':
                    return { ir: bin('IMul', toInt32(a(0, T.I)), toInt32(a(1, T.I)), T.I), jt: T.I };
                case 'fround': {
                    const v = a(0, T.F);
                    // fround(f op f) is the float operation
                    const ir = v.ir as { BinOp?: { op: string; lhs: unknown; rhs: unknown } };
                    const fop: Record<string, string> = { DAdd: 'FAdd', DSub: 'FSub', DMul: 'FMul', DDiv: 'FDiv' };
                    if (ir.BinOp && fop[ir.BinOp.op]) {
                        const unF2D = (x: unknown) => {
                            const u = x as { UnOp?: { op: string; operand: unknown } };
                            if (u.UnOp?.op === 'F2D') return u.UnOp.operand;
                            if (u.UnOp?.op === 'I2D') return un('I2F', u.UnOp.operand, T.F);
                            const dc = x as { DoubleConst?: number };
                            if (typeof dc.DoubleConst === 'number') return { FloatConst: Math.fround(dc.DoubleConst) };
                            return un('D2F', x, T.F);
                        };
                        return { ir: bin(fop[ir.BinOp.op], unF2D(ir.BinOp.lhs), unF2D(ir.BinOp.rhs), T.F), jt: T.F };
                    }
                    return { ir: conv(v, T.F), jt: T.F };
                }
                case 'sqrt':
                case 'sin':
                case 'cos':
                case 'tan':
                case 'asin':
                case 'acos':
                case 'atan':
                case 'exp':
                case 'log':
                case 'cbrt':
                case 'floor':
                case 'ceil':
                case 'abs':
                    return { ir: { Invoke: { kind: 'Static', method: memberRef('java/lang/Math', m, '(D)D'), receiver: null, args: [conv(a(0), T.D)], ret_ty: 'Double' } }, jt: T.D };
                case 'round':
                    return { ir: { Invoke: { kind: 'Static', method: memberRef('java/lang/Math', 'floor', '(D)D'), receiver: null, args: [bin('DAdd', conv(a(0), T.D), D(0.5), T.D)], ret_ty: 'Double' } }, jt: T.D };
                case 'atan2':
                case 'pow':
                case 'min':
                case 'max':
                    return {
                        ir: { Invoke: { kind: 'Static', method: memberRef('java/lang/Math', m, '(DD)D'), receiver: null, args: [conv(a(0), T.D), conv(a(1), T.D)], ret_ty: 'Double' } },
                        jt: T.D,
                    };
                case 'random':
                    return { ir: { Invoke: { kind: 'Static', method: memberRef('java/lang/Math', 'random', '()D'), receiver: null, args: [], ret_ty: 'Double' } }, jt: T.D };
                case 'trunc':
                    return { ir: un('L2D', un('D2L', conv(a(0), T.D), T.J), T.D), jt: T.D };
            }
            return null;
        }
        if (obj === 'BigInt' && m === 'asIntN') {
            const bits = a(0);
            const v = a(1, T.J);
            if ((bits.ir as { IntConst?: number }).IntConst === 32) return { ir: un('I2L', un('L2I', conv(v, T.J), T.I), T.J), jt: T.J };
            return { ir: conv(v, T.J), jt: T.J };
        }
        if (obj === 'ObjectOps' && m === 'useFiber') return null;
        // synchronized and Object.wait: the module's monitors ($wasm/$monitor.ts), when the client
        // locks objects of its own classes (lockRoots); others go on to std's inside them
        // (not in $monitor.ts itself, whose fallbacks are std's)
        if (obj === 'ObjectOps' && lockRoots.size > 0 && (m === 'enterMonitor' || m === 'monitorExit' || m === 'wait') && e.arguments.length > 0 && !relModule(e.getSourceFile().fileName).startsWith('$wasm/')) {
            const name = m === 'enterMonitor' ? (inSuspendingMethod(e) ? 'enter' : 'enterSync') : m === 'monitorExit' ? 'exit' : 'wait';
            const mdecl = clientClasses.get(MONITOR)!.members.find((x): x is ts.MethodDeclaration => ts.isMethodDeclaration(x) && ts.isIdentifier(x.name) && x.name.text === name)!;
            const sig = methodSig(mdecl);
            const target = conv(a(0), T.O);
            const args = m === 'wait'
                ? [target, e.arguments[1] ? conv(a(1, T.J), T.J) : L(0n), e.arguments[2] ? conv(a(2, T.D), T.D) : D(0)]
                : [target, e.arguments[1] ? conv(a(1, T.D), T.D) : D(0)];
            return { ir: { Invoke: { kind: 'Static', method: memberRef(MONITOR, name, sig.descriptor), receiver: null, args, ret_ty: irType(sig.ret) } }, jt: sig.ret };
        }
        // a finalizer's `ObjectOps.finalize(this)`, Object.finalize()V: nothing to do (and no
        // need to show the stand-in to JavaScript)
        if (obj === 'ObjectOps' && m === 'finalize') return { ir: I(0), jt: T.I };
        // an array's clone(): a copy made in the module (the runtime's would be a JS array, which
        // no wasm array cast accepts)
        if (obj === 'ObjectOps' && m === 'clone' && e.arguments.length === 1 && jtOfType(checker.getTypeAtLocation(e.arguments[0])).k === 'A') {
            const v = a(0);
            if (v.jt.k === 'A') {
                const d = desc(v.jt);
                return { ir: { Invoke: { kind: 'Static', method: memberRef('$arr', 'clone', `(${d})${d}`), receiver: null, args: [v.ir], ret_ty: irType(v.jt) } }, jt: v.jt };
            }
        }
        if (obj === 'ObjectOps' && m === 'detach') {
            // detach(asyncCall()): the call, started on its own stack (a spawn) and not waited for
            const v = this.expr(e.arguments[0], undefined, true);
            if (v.jt.k === 'V') return v;
            return null;
        }
        // `x.fill(null)` on a fresh array is the array itself
        if (m === 'fill' && ts.isNewExpression(callee.expression) && e.arguments.length === 1 && e.arguments[0].kind === ts.SyntaxKind.NullKeyword) {
            return this.expr(callee.expression, want);
        }
        return null;
    }
}

const COMPOUND: Partial<Record<ts.SyntaxKind, string>> = {
    [ts.SyntaxKind.PlusEqualsToken]: '+',
    [ts.SyntaxKind.MinusEqualsToken]: '-',
    [ts.SyntaxKind.AsteriskEqualsToken]: '*',
    [ts.SyntaxKind.SlashEqualsToken]: '/',
    [ts.SyntaxKind.PercentEqualsToken]: '%',
    [ts.SyntaxKind.AmpersandEqualsToken]: '&',
    [ts.SyntaxKind.BarEqualsToken]: '|',
    [ts.SyntaxKind.CaretEqualsToken]: '^',
    [ts.SyntaxKind.LessThanLessThanEqualsToken]: '<<',
    [ts.SyntaxKind.GreaterThanGreaterThanEqualsToken]: '>>',
    [ts.SyntaxKind.GreaterThanGreaterThanGreaterThanEqualsToken]: '>>>',
};
const ARITH: Partial<Record<ts.SyntaxKind, string>> = {
    [ts.SyntaxKind.PlusToken]: '+',
    [ts.SyntaxKind.MinusToken]: '-',
    [ts.SyntaxKind.AsteriskToken]: '*',
    [ts.SyntaxKind.SlashToken]: '/',
    [ts.SyntaxKind.PercentToken]: '%',
    [ts.SyntaxKind.AmpersandToken]: '&',
    [ts.SyntaxKind.BarToken]: '|',
    [ts.SyntaxKind.CaretToken]: '^',
    [ts.SyntaxKind.LessThanLessThanToken]: '<<',
    [ts.SyntaxKind.GreaterThanGreaterThanToken]: '>>',
    [ts.SyntaxKind.GreaterThanGreaterThanGreaterThanToken]: '>>>',
};
const CMP: Partial<Record<ts.SyntaxKind, string>> = {
    [ts.SyntaxKind.EqualsEqualsEqualsToken]: 'Eq',
    [ts.SyntaxKind.EqualsEqualsToken]: 'Eq',
    [ts.SyntaxKind.ExclamationEqualsEqualsToken]: 'Ne',
    [ts.SyntaxKind.ExclamationEqualsToken]: 'Ne',
    [ts.SyntaxKind.LessThanToken]: 'Lt',
    [ts.SyntaxKind.LessThanEqualsToken]: 'Le',
    [ts.SyntaxKind.GreaterThanToken]: 'Gt',
    [ts.SyntaxKind.GreaterThanEqualsToken]: 'Ge',
};

/**
 * Whether a catch clause takes only checked exceptions: its body is lazarus's dispatch on the
 * caught value (`if ($ex instanceof A) ... else throw $ex`, or `if (!($ex instanceof A)) throw $ex`)
 * over classes below java.lang.Exception and not below RuntimeException. Traps become
 * NullPointerException, ArrayIndexOutOfBoundsException, ArithmeticException or
 * ClassCastException, all RuntimeExceptions, so such a catch never sees one.
 */
function catchesCheckedOnly(c: ts.CatchClause): boolean {
    const v = c.variableDeclaration;
    if (!v || !ts.isIdentifier(v.name)) return false;
    const name = v.name.text;
    const strip = (e: ts.Expression): ts.Expression => (ts.isParenthesizedExpression(e) ? strip(e.expression) : e);
    const isRethrow = (st: ts.Statement | undefined): boolean => {
        if (!st) return false;
        if (ts.isBlock(st)) return st.statements.length === 1 && isRethrow(st.statements[0]);
        return ts.isThrowStatement(st) && ts.isIdentifier(strip(st.expression)) && (strip(st.expression) as ts.Identifier).text === name;
    };
    // the classes `$ex instanceof A || $ex instanceof B` tests, or null for anything else
    const tested = (e: ts.Expression): ts.Expression[] | null => {
        e = strip(e);
        if (ts.isBinaryExpression(e) && e.operatorToken.kind === ts.SyntaxKind.BarBarToken) {
            const l = tested(e.left);
            const r = tested(e.right);
            return l && r ? [...l, ...r] : null;
        }
        if (ts.isBinaryExpression(e) && e.operatorToken.kind === ts.SyntaxKind.InstanceOfKeyword && ts.isIdentifier(strip(e.left)) && (strip(e.left) as ts.Identifier).text === name) return [e.right];
        return null;
    };
    const classes: ts.Expression[] = [];
    // after the fiber set again (a catch following an await starts with ObjectOps.setFiber($fiber))
    let at = 0;
    const stmts = c.block.statements;
    while (at < stmts.length && ts.isExpressionStatement(stmts[at]) && stmts[at].getText().startsWith('ObjectOps.setFiber(')) at++;
    const first = stmts[at];
    if (!first || !ts.isIfStatement(first)) return false;
    const cond = strip(first.expression);
    if (ts.isPrefixUnaryExpression(cond) && cond.operator === ts.SyntaxKind.ExclamationToken) {
        // if (!($ex instanceof A)) throw $ex; ...
        const t = tested(cond.operand);
        if (!t || first.elseStatement || !isRethrow(first.thenStatement)) return false;
        classes.push(...t);
    } else {
        // if ($ex instanceof A) {...} else if ($ex instanceof B) {...} else throw $ex;
        let cur: ts.Statement | undefined = first;
        while (cur && ts.isIfStatement(cur)) {
            const t = tested(cur.expression);
            if (!t) return false;
            classes.push(...t);
            cur = cur.elseStatement;
        }
        if (!isRethrow(cur)) return false;
        if (stmts.length !== at + 1) return false;
    }
    return classes.length > 0 && classes.every(isCheckedException);
}

/** A class below java.lang.Exception and not below RuntimeException (nor Exception itself). */
function isCheckedException(e: ts.Expression): boolean {
    let decl = classDeclOfSymbol(resolveSymbol(e));
    if (!decl || !decl.name) return false;
    if (['Exception', 'Throwable', 'Error', 'RuntimeException'].includes(decl.name.text)) return false;
    for (let depth = 0; decl && depth < 32; depth++) {
        const n = decl.name?.text;
        if (n === 'RuntimeException' || n === 'Error' || n === 'Throwable' || n === 'RangeError' || n === 'TypeError') return false;
        if (n === 'Exception') return true;
        const h: ts.HeritageClause | undefined = decl.heritageClauses?.find((x) => x.token === ts.SyntaxKind.ExtendsKeyword);
        if (!h || !ts.isClassDeclaration(decl)) return false;
        decl = classDeclOfSymbol(resolveSymbol(h.types[0].expression));
    }
    return false;
}

/** A JS string builtin (wasm:js-string) call: `length(s)`, `charCodeAt(s, i)`. */
function jsString(name: 'length' | 'charCodeAt', args: unknown[]): unknown {
    const descriptor = name === 'length' ? '(Ljava/lang/String;)I' : '(Ljava/lang/String;I)I';
    return { Invoke: { kind: 'Static', method: memberRef('$jsstr', name, descriptor), receiver: null, args, ret_ty: 'Int' } };
}

/**
 * A runtime constant (`static readonly MIN_VALUE: number = 0x0000`, `Integer.MAX_VALUE`) read by
 * the client: its literal, so no import is called for it.
 */
function runtimeConstant(e: ts.PropertyAccessExpression): Lowered | null {
    const decl = resolveSymbol(e.name)?.declarations?.[0];
    if (!decl || !ts.isPropertyDeclaration(decl) || !decl.initializer || isClientFile(decl.getSourceFile().fileName)) return null;
    const mods = ts.getCombinedModifierFlags(decl);
    if (!(mods & ts.ModifierFlags.Static) || !(mods & ts.ModifierFlags.Readonly)) return null;
    let init: ts.Expression = decl.initializer;
    let neg = false;
    if (ts.isPrefixUnaryExpression(init) && init.operator === ts.SyntaxKind.MinusToken) {
        neg = true;
        init = init.operand;
    }
    const jt = jtOfTypeNode(decl.type);
    if (ts.isNumericLiteral(init)) {
        const n = (neg ? -1 : 1) * Number(init.text);
        if (jt && (jt.k === 'D' || jt.k === 'F') && !(Number.isInteger(n) && n >= -2147483648 && n <= 2147483647)) return { ir: D(n), jt: T.D };
        if (Number.isInteger(n) && n >= -2147483648 && n <= 4294967295) return { ir: I(n), jt: n > 2147483647 ? T.U : T.I };
        return { ir: D(n), jt: T.D };
    }
    if (ts.isBigIntLiteral(init)) return { ir: L((neg ? -1n : 1n) * BigInt(init.text.slice(0, -1))), jt: T.J };
    if (ts.isStringLiteral(init) && !neg) return { ir: { StringConst: init.text }, jt: T.S };
    return null;
}

/** `a[i]` without a check: the backend emits a bare array.get (lazarus proved it in range). */
function uncheckedGet(arr: Lowered, index: unknown): unknown {
    const e = (arr.jt as { k: 'A'; e: Elem }).e;
    const et = jtOfElem(e);
    return { Invoke: { kind: 'Static', method: memberRef('$arr', 'get', `(${desc(arr.jt)}I)${elemDesc(e)}`), receiver: null, args: [arr.ir, index], ret_ty: irType(et) } };
}

/** `a[i] = v` without a check. */
function uncheckedSet(arr: Lowered, index: unknown, value: unknown): unknown {
    const e = (arr.jt as { k: 'A'; e: Elem }).e;
    return { Invoke: { kind: 'Static', method: memberRef('$arr', 'set', `(${desc(arr.jt)}I${elemDesc(e)})V`), receiver: null, args: [arr.ir, index, value], ret_ty: 'Void' } };
}

function invert(c: unknown): unknown {
    const x = c as Record<string, any>;
    if (x.IntCmp) return { IntCmp: { ...x.IntCmp, op: { Eq: 'Ne', Ne: 'Eq', Lt: 'Ge', Ge: 'Lt', Gt: 'Le', Le: 'Gt' }[x.IntCmp.op as string] } };
    if (x.IsNull) return { IsNull: { ...x.IsNull, is_null: !x.IsNull.is_null } };
    if (x.RefCmp) return { RefCmp: { ...x.RefCmp, eq: !x.RefCmp.eq } };
    if (x.And) return { Or: [invert(x.And[0]), invert(x.And[1])] };
    if (x.Or) return { And: [invert(x.Or[0]), invert(x.Or[1])] };
    return c;
}

function boolValue(cond: unknown): Lowered {
    return { ir: { Ternary: { cond, then_expr: I(1), else_expr: I(0), ty: 'Int' } }, jt: T.Z };
}

function numKind(a: JT, b: JT): 'I' | 'J' | 'F' | 'D' {
    if (a.k === 'J' || b.k === 'J') return 'J';
    if (intLike(a) && intLike(b)) return 'I';
    if ((a.k === 'F' || intLike(a)) && (b.k === 'F' || intLike(b)) && (a.k === 'F' || b.k === 'F')) return 'D';
    return 'D';
}

function isNumericHint(t: JT): JT | undefined {
    if (t.k === 'D' || t.k === 'F' || t.k === 'J') return t;
    return undefined;
}

function unify(a: JT, b: JT): JT {
    if (a.k === 'N') return b;
    if (b.k === 'N') return a;
    if (a.k === b.k && a.k !== 'R') return a;
    if (a.k === 'R' && b.k === 'R') return a.c === b.c ? a : T.O;
    if (intLike(a) && intLike(b)) return T.I;
    const k = numKind(a, b);
    if (!isRef(a) && !isRef(b)) return k === 'I' ? T.I : k === 'J' ? T.J : T.D;
    return T.O;
}

function jtOfDesc(d: string): JT {
    switch (d[0]) {
        case 'I':
        case 'B':
        case 'S':
        case 'C':
            return T.I;
        case 'Z':
            return T.Z;
        case 'F':
            return T.F;
        case 'D':
            return T.D;
        case 'J':
            return T.J;
        case 'V':
            return T.V;
    }
    if (d === 'Ljava/lang/String;') return T.S;
    if (d.startsWith('L')) return d === 'Ljava/lang/Object;' ? T.O : { k: 'R', c: d.slice(1, -1) };
    if (d.startsWith('[')) {
        const elem = (x: string): Elem => {
            const prim: Record<string, Elem> = { Z: 'Boolean', B: 'Byte', S: 'Short', C: 'Char', I: 'Int', J: 'Long', F: 'Float', D: 'Double' };
            if (prim[x]) return prim[x];
            if (x[0] === '[') return { Array: elem(x.slice(1)) };
            return { Ref: x.slice(1, -1) };
        };
        return { k: 'A', e: elem(d.slice(1)) };
    }
    return T.O;
}

/** The parameter descriptors of a method descriptor. */
function jvmParamDescs(d: string): string[] {
    const out: string[] = [];
    let i = 1;
    while (i < d.length && d[i] !== ')') {
        const start = i;
        while (d[i] === '[') i++;
        i = d[i] === 'L' ? d.indexOf(';', i) + 1 : i + 1;
        out.push(d.slice(start, i));
    }
    return out;
}

const PRIM_ARRAY_DESC = /^\[[ZBSCIJFD]$/;

/** How a native's argument crosses: as the TypeScript holds it (the bridge passes that on). */
function jniArgDesc(t: JT, jvm: string): string {
    switch (t.k) {
        case 'I':
        case 'U':
            return 'I';
        case 'Z':
        case 'F':
        case 'D':
        case 'J':
            return t.k;
        case 'S':
            return 'Ljava/lang/String;';
        case 'A':
            return typeof t.e === 'string' ? desc(t) : '[Ljava/lang/Object;';
        case 'N':
            return PRIM_ARRAY_DESC.test(jvm) ? jvm : 'Ljava/lang/Object;';
        default:
            return 'Ljava/lang/Object;';
    }
}

/** A native's result as the TypeScript holds it, from its JVM descriptor. */
function jniRet(d: string): JT {
    switch (d[0]) {
        case 'V':
            return T.V;
        case 'Z':
            return T.Z;
        case 'J':
            return T.J;
        case 'F':
            return T.F;
        case 'D':
            return T.D;
        case 'I':
        case 'S':
        case 'B':
        case 'C':
            return T.I;
    }
    if (PRIM_ARRAY_DESC.test(d)) return jtOfDesc(d);
    return T.O;
}

/** Runtime members typed `number` return a double; `int`-typed ones an int. */
function numericFromStd(t: JT): JT {
    return t;
}

/** Parameters a call must give: those before the first optional or defaulted one. */
function requiredParams(decl: ts.SignatureDeclaration): number {
    const i = decl.parameters.findIndex((p) => !!p.questionToken || !!p.initializer || !!p.dotDotDotToken);
    return i < 0 ? decl.parameters.length : i;
}

function returnsPromise(decl: ts.SignatureDeclaration): boolean {
    if (hasMod(decl, ts.SyntaxKind.AsyncKeyword)) return true;
    const sig = checker.getSignatureFromDeclaration(decl);
    if (!sig) return false;
    const rt = checker.getReturnTypeOfSignature(sig);
    const has = (t: ts.Type): boolean => (t.isUnion() ? t.types.some(has) : t.getSymbol()?.name === 'Promise');
    return has(rt);
}

function splitId(id: string): [string, string] {
    const i = id.indexOf('#');
    if (i < 0) return [id, id.split('/').pop()!];
    return [id.slice(0, i), id.slice(i + 1)];
}

function methodOwner(decl: ts.Declaration): { id: string; objectLiteral: boolean } {
    const p = decl.parent;
    if (ts.isClassDeclaration(p) || ts.isClassExpression(p) || ts.isInterfaceDeclaration(p)) return { id: classIdOf(p), objectLiteral: false };
    if (ts.isObjectLiteralExpression(p) && ts.isVariableDeclaration(p.parent) && ts.isIdentifier(p.parent.name)) {
        const rel = relModule(p.getSourceFile().fileName);
        return { id: `${rel.startsWith('std/') ? rel.slice(4) : rel}#${p.parent.name.text}`, objectLiteral: true };
    }
    if (ts.isSourceFile(p)) {
        const rel = relModule(p.fileName);
        return { id: `${rel.startsWith('std/') ? rel.slice(4) : rel}#`, objectLiteral: true };
    }
    return { id: '$lib#?', objectLiteral: true };
}

// ---------------------------------------------------------------- classes to IR

function stmtFix(s: unknown): unknown {
    // array stores lowered from arrayPut* calls arrive as `{ Expr: { $stmt: ... } }`
    const x = s as Record<string, any>;
    if (x?.Ir?.Expr?.$stmt) return { Ir: x.Ir.Expr.$stmt };
    for (const k of Object.keys(x ?? {})) {
        const v = x[k];
        if (Array.isArray(v)) x[k] = v.map((y) => (typeof y === 'object' ? stmtFix(y) : y));
        else if (v && typeof v === 'object') x[k] = stmtFix(v);
    }
    return x;
}

function lowerMethod(cls: ts.ClassLikeDeclaration, id: string, decl: ts.MethodDeclaration | ts.ConstructorDeclaration | null, opts: {
    name: string;
    isStatic: boolean;
    params: readonly ts.ParameterDeclaration[];
    /** The parameters' types, when not their declared ones (an `overloadGuard` method's). */
    paramJts?: JT[];
    ret: JT;
    body: (m: MethodLowering) => unknown[];
    access?: number;
    mapped?: string;
}): OutMethod {
    const m = new MethodLowering(cls, id, opts.isStatic, opts.ret);
    if (decl) noteLocation(decl);
    else currentLoc = `${id}.${opts.name}`;
    opts.params.forEach((p, i) => m.addParam(p, opts.paramJts?.[i]));
    let body: unknown[];
    try {
        body = opts.body(m);
    } catch (err) {
        warn(`lowering failed in ${id}.${opts.name}: ${(err as Error).message}`);
        if (process.env.FE_STACK) console.error((err as Error).stack);
        body = [{ Ir: { Expr: trap(`lowering failed: ${(err as Error).message}`) } }];
    }
    const params = opts.params.map((p, i) => opts.paramJts?.[i] ?? paramJT(p));
    const descriptor = '(' + params.map(desc).join('') + ')' + desc(opts.ret);
    void decl;
    return {
        name: opts.name,
        descriptor,
        access: (opts.isStatic ? ACC_STATIC : 0) | (opts.access ?? 0),
        mapped: opts.mapped ?? null,
        params: m.params,
        locals: m.localsOut,
        stack_regs: m.usesException ? [[{ slot: 0, bucket: 'Ref' }, { Ref: 'java/lang/Object' }]] : [],
        body: body.map(stmtFix),
        optimized: false,
    };
}

function fieldInitStmts(m: MethodLowering, cls: ts.ClassLikeDeclaration, id: string, statics: boolean): unknown[] {
    const out: unknown[] = [];
    const fin = statics ? null : finFields(cls);
    for (const mem of cls.members) {
        noteLocation(mem);
        if (fin && ts.isPropertyDeclaration(mem) && ts.isIdentifier(mem.name) && mem.name.text === '$fin' && mem.initializer) {
            // `ObjectOps.trackFinalizer(this, { a: null, ... }, ...)`: a new bag with these values,
            // registered for `$fin.run` with the object (the glue's FinalizationRegistry)
            const init = mem.initializer;
            const lit = ts.isCallExpression(init) ? init.arguments.find(ts.isObjectLiteralExpression) : undefined;
            out.push({ Ir: { PutField: { field: memberRef(id, '$fin', desc(finBagJT(id))), receiver: { This: id }, value: { Alloc: finBagId(id) } } } });
            const bag = finBagOf(id, { This: id });
            for (const p of lit?.properties ?? []) {
                if (!ts.isPropertyAssignment(p) || !ts.isIdentifier(p.name)) continue;
                const jt = jtOfTypeNode(fin.get(p.name.text)) ?? T.O;
                const field = memberRef(finBagId(id), p.name.text, desc(jt));
                const pa = p;
                out.push(...m.withPre(() => [{ Ir: { PutField: { field, receiver: bag, value: conv(m.expr(pa.initializer, jt), jt) } } }]));
            }
            const track = memberRef('$fintrack', 'track', '(Ljava/lang/Object;Ljava/lang/Object;I)V');
            out.push({ Ir: { Expr: { Invoke: { kind: 'Static', method: track, receiver: null, args: [{ This: id }, bag, I(finIndex(id))], ret_ty: 'Void' } } } });
            continue;
        }
        if (ts.isPropertyDeclaration(mem) && mem.initializer) {
            if (interfaceStatics.has(id) && interfaceTokenMember(mem)) continue;
            const f = fieldInfo(mem);
            if (f.isStatic !== statics) continue;
            out.push(
                ...m.withPre(() => {
                    const v = conv(m.expr(mem.initializer!, f.jt), f.jt);
                    const field = memberRef(id, f.name, desc(f.jt));
                    return [statics ? { Ir: { PutStatic: { field, value: v } } } : { Ir: { PutField: { field, receiver: { This: id }, value: v } } }];
                }),
            );
        } else if (statics && ts.isClassStaticBlockDeclaration(mem)) {
            out.push(...m.block(mem.body.statements));
        }
    }
    if (statics) for (const block of afterClass.get(id) ?? []) out.push(...m.block(block.statements));
    return out;
}

// The client classes whose objects the client locks (synchronized, Object.wait): the topmost of
// each, when its superclass is java.lang.Object, gets the module's lock (tools/wasm/runtime/
// $Lockable.ts) as its superclass instead, and $monitor.ts locks their objects without a call out.
// A hierarchy under a runtime class keeps std's monitors (the runtime superclass stays).
const LOCKABLE = '$wasm/$Lockable#Lockable';
const MONITOR = '$wasm/$monitor#Monitor';
const lockRoots = new Set<string>();
if (clientClasses.has(LOCKABLE) && clientClasses.has(MONITOR)) {
    for (const sf of program.getSourceFiles()) {
        if (!isClientFile(sf.fileName) || relModule(sf.fileName).startsWith('$wasm/')) continue;
        const visit = (n: ts.Node) => {
            if (ts.isCallExpression(n) && ts.isPropertyAccessExpression(n.expression) && ts.isIdentifier(n.expression.expression) && n.expression.expression.text === 'ObjectOps' && ['enterMonitor', 'monitorExit', 'wait'].includes(n.expression.name.text) && n.arguments.length > 0) {
                const t = jtOfType(checker.getTypeAtLocation(n.arguments[0]));
                if (t.k === 'R' && clientClasses.has(t.c)) {
                    let root: string | null = t.c;
                    for (;;) {
                        const s = superClassDecl(clientClasses.get(root)!);
                        if (!s) break;
                        if (!clientClasses.has(s.id)) {
                            root = null;
                            break;
                        }
                        root = s.id;
                    }
                    if (root && !root.startsWith('$wasm/')) lockRoots.add(root);
                }
            }
            ts.forEachChild(n, visit);
        };
        visit(sf);
    }
    // The unoptimized module can retain Monitor.current_fiber even without a client lock.
    // The glue drops this external if the compiler doesn't import it.
    external({ kind: 'static', module: 'jvm/object', symbol: 'ObjectOps', member: 'fiber', params: [], ret: 'D', await: false });
}

/** Whether `n` is in a method that may suspend (async, or a resumable `*` body). */
function inSuspendingMethod(n: ts.Node): boolean {
    for (let p: ts.Node | undefined = n.parent; p; p = p.parent) {
        if (ts.isFunctionLike(p)) return hasMod(p, ts.SyntaxKind.AsyncKeyword) || !!(p as ts.FunctionLikeDeclarationBase).asteriskToken;
    }
    return false;
}

for (const [id, cls] of clientClasses) {
    const sup = superClassDecl(cls);
    const ifaces = (cls.heritageClauses?.find((h) => h.token === ts.SyntaxKind.ImplementsKeyword)?.types ?? [])
        .map((t) => classDeclOfSymbol(resolveSymbol(t.expression)))
        .filter((d): d is NonNullable<typeof d> => !!d)
        .map(classIdOf);
    const out: OutClass = {
        name: id,
        mapped: id,
        super: lockRoots.has(id) ? LOCKABLE : sup ? sup.id : null,
        interfaces: ifaces,
        access: hasMod(cls, ts.SyntaxKind.AbstractKeyword) ? ACC_ABSTRACT : 0,
        fields: [],
        methods: [],
    };
    const fin = finFields(cls);
    for (const mem of cls.members) {
        if (ts.isPropertyDeclaration(mem)) {
            if (fin && ts.isIdentifier(mem.name) && mem.name.text === '$fin') {
                // the finalizer's state bag: a struct of its own, which outlives the object
                out.fields.push({ name: '$fin', descriptor: desc(finBagJT(id)), access: 0, constant: null, mapped: null });
                outClasses.push({
                    name: finBagId(id),
                    mapped: null,
                    super: null,
                    interfaces: [],
                    access: 0,
                    fields: [...fin].map(([name, type]) => ({ name, descriptor: desc(jtOfTypeNode(type) ?? T.O), access: 0, constant: null, mapped: null })),
                    methods: [],
                });
                continue;
            }
            const f = fieldInfo(mem);
            out.fields.push({ name: f.name, descriptor: desc(f.jt), access: f.isStatic ? ACC_STATIC : 0, constant: null, mapped: null });
        }
    }
    syntheticMethods = [];
    // methods
    for (const mem of cls.members) {
        if (!ts.isMethodDeclaration(mem) || !(ts.isIdentifier(mem.name) || ts.isPrivateIdentifier(mem.name))) continue;
        const isStatic = hasMod(mem, ts.SyntaxKind.StaticKeyword);
        const { ret } = methodSig(mem);
        if (!mem.body) {
            const { descriptor } = methodSig(mem);
            out.methods.push({ name: mem.name.text, descriptor, access: ACC_ABSTRACT, mapped: null, params: [], locals: [], stack_regs: [], body: null, optimized: false });
            continue;
        }
        const priv = hasMod(mem, ts.SyntaxKind.PrivateKeyword) || mem.name.text.startsWith('$init_');
        const og = overloadGuard(mem);
        if (og) {
            // Java's two overloads (overloadGuard): the override, its body after the guard, and
            // the other, the guard's call
            const [name, access] = [mem.name.text, priv ? ACC_PRIVATE : 0];
            out.methods.push(
                lowerMethod(cls, id, mem, { name, isStatic, params: mem.parameters, paramJts: og.num, ret, access, body: (m) => m.block(mem.body!.statements.slice(1)) }),
                lowerMethod(cls, id, mem, { name, isStatic, params: mem.parameters.slice(0, 1), paramJts: [og.other], ret, access, body: (m) => m.stmt(og.guard.thenStatement) }),
            );
            continue;
        }
        out.methods.push(
            lowerMethod(cls, id, mem, {
                name: mem.name.text,
                isStatic,
                params: mem.parameters,
                ret,
                access: priv ? ACC_PRIVATE : 0,
                body: (m) => {
                    if (!mem.asteriskToken) return m.block(mem.body!.statements);
                    // a resumable body: its `yield* suspendOn(call)` calls suspend in place here; the
                    // thread's fiber, as runWithSuspension keeps it, is set again after each
                    m.fiberLocal = m.temp(T.D);
                    const fiber = m.callExternalStatic('jvm/object', 'ObjectOps', 'fiber', [], [], T.D);
                    return [m.assignLocal(m.fiberLocal, fiber), ...m.block(mem.body!.statements)];
                },
            }),
        );
    }
    // constructors: one `<init>` per Java constructor
    const impl = ctorImpl(cls);
    const fieldInits = (m: MethodLowering) => fieldInitStmts(m, cls, id, false);
    if (impl && isDispatcher(impl)) {
        const overloads = ctorOverloads(cls);
        const superCall = impl.body!.statements.find((s) => ts.isExpressionStatement(s) && ts.isCallExpression(s.expression) && s.expression.expression.kind === ts.SyntaxKind.SuperKeyword);
        const inits = cls.members.filter((mm): mm is ts.MethodDeclaration => ts.isMethodDeclaration(mm) && ts.isIdentifier(mm.name) && mm.name.text.startsWith('$init_'));
        const paramsOf = (d: ts.SignatureDeclaration) => d.parameters.map((p) => desc(paramJT(p))).join('');
        overloads.forEach((ov) => {
            // the `$init_` method with the overload's parameter types (none: an empty constructor,
            // e.g. one an async factory finishes)
            const target = inits.find((mm) => !hasMod(mm, ts.SyntaxKind.AsyncKeyword) && paramsOf(mm) === paramsOf(ov));
            out.methods.push(
                lowerMethod(cls, id, ov, {
                    name: '<init>',
                    isStatic: false,
                    params: ov.parameters,
                    ret: T.V,
                    body: (m) => {
                        const pre = superCall ? m.stmt(superCall) : [];
                        if (!target) return [...pre, ...fieldInits(m)];
                        const { descriptor } = methodSig(target);
                        const args = ov.parameters.map((p) => m.localExpr(m.locals.get(checker.getSymbolAtLocation(p.name)!)!));
                        return [
                            ...pre,
                            ...fieldInits(m),
                            { Ir: { Expr: { Invoke: { kind: 'Special', method: memberRef(id, (target.name as ts.Identifier).text, descriptor), receiver: { This: id }, args, ret_ty: 'Void' } } } },
                        ];
                    },
                }),
            );
        });
    } else {
        const params = impl?.parameters ?? ts.factory.createNodeArray<ts.ParameterDeclaration>();
        out.methods.push(
            lowerMethod(cls, id, impl ?? null, {
                name: '<init>',
                isStatic: false,
                params,
                ret: T.V,
                body: (m) => {
                    const stmts = impl?.body?.statements ?? ts.factory.createNodeArray<ts.Statement>();
                    const superIdx = stmts.findIndex((s) => ts.isExpressionStatement(s) && ts.isCallExpression(s.expression) && s.expression.expression.kind === ts.SyntaxKind.SuperKeyword);
                    const before: unknown[] = [];
                    if (superIdx >= 0) before.push(...m.block(stmts.slice(0, superIdx + 1)));
                    else if (sup) {
                        // implicit super()
                        if (clientClasses.has(sup.id)) {
                            before.push({ Ir: { Expr: { Invoke: { kind: 'Special', method: memberRef(sup.id, '<init>', '()V'), receiver: { This: id }, args: [], ret_ty: 'Void' } } } });
                        }
                    }
                    return [...before, ...fieldInits(m), ...m.block(stmts.slice(superIdx + 1))];
                },
            }),
        );
    }
    // static initializer: field initializers and static blocks, in order
    if (afterClass.has(id) || cls.members.some((mm) => (ts.isPropertyDeclaration(mm) && mm.initializer && hasMod(mm, ts.SyntaxKind.StaticKeyword)) || ts.isClassStaticBlockDeclaration(mm))) {
        out.methods.push(
            lowerMethod(cls, id, null, {
                name: '<clinit>',
                isStatic: true,
                params: [],
                ret: T.V,
                body: (m) => fieldInitStmts(m, cls, id, true),
            }),
        );
    }
    out.methods.push(...syntheticMethods);
    syntheticMethods = [];
    outClasses.push(out);
}

// interfaces: abstract methods only (calls on them dispatch to the implementing classes)
for (const [id, decl] of clientInterfaces) {
    const supers = (decl.heritageClauses ?? [])
        .flatMap((h) => h.types.map((t) => classDeclOfSymbol(resolveSymbol(t.expression))))
        .filter((d): d is NonNullable<typeof d> => !!d)
        .map(classIdOf)
        .filter(isClientType);
    const methods: OutMethod[] = [];
    for (const mem of decl.members) {
        if (!ts.isMethodSignature(mem) || !ts.isIdentifier(mem.name)) continue;
        const { descriptor } = methodSig(mem);
        if (methods.some((m) => m.name === mem.name.getText() && m.descriptor === descriptor)) continue;
        methods.push({ name: (mem.name as ts.Identifier).text, descriptor, access: ACC_ABSTRACT, mapped: null, params: [], locals: [], stack_regs: [], body: null, optimized: false });
    }
    // its static fields, static methods and static initializer (as a JVM interface has them)
    const fields: OutClass['fields'] = [];
    const statics = interfaceStatics.get(id);
    if (statics) {
        syntheticMethods = [];
        for (const mem of statics.members) {
            if (interfaceTokenMember(mem)) continue;
            if (ts.isPropertyDeclaration(mem) && ts.isIdentifier(mem.name)) {
                const f = fieldInfo(mem);
                fields.push({ name: f.name, descriptor: desc(f.jt), access: ACC_STATIC, constant: null, mapped: null });
            } else if (ts.isMethodDeclaration(mem) && ts.isIdentifier(mem.name) && mem.body) {
                const body = mem.body;
                methods.push(
                    lowerMethod(statics, id, mem, {
                        name: mem.name.text,
                        isStatic: true,
                        params: mem.parameters,
                        ret: methodSig(mem).ret,
                        access: hasMod(mem, ts.SyntaxKind.PrivateKeyword) ? ACC_PRIVATE : 0,
                        body: (m) => {
                            if (!mem.asteriskToken) return m.block(body.statements);
                            m.fiberLocal = m.temp(T.D);
                            const fiber = m.callExternalStatic('jvm/object', 'ObjectOps', 'fiber', [], [], T.D);
                            return [m.assignLocal(m.fiberLocal, fiber), ...m.block(body.statements)];
                        },
                    }),
                );
            }
        }
        const initialized = afterClass.has(id) || statics.members.some(
            (mm) => !interfaceTokenMember(mm) && ((ts.isPropertyDeclaration(mm) && mm.initializer && hasMod(mm, ts.SyntaxKind.StaticKeyword)) || ts.isClassStaticBlockDeclaration(mm)),
        );
        if (initialized) {
            methods.push(lowerMethod(statics, id, null, { name: '<clinit>', isStatic: true, params: [], ret: T.V, body: (m) => fieldInitStmts(m, statics, id, true) }));
        }
        methods.push(...syntheticMethods);
        syntheticMethods = [];
    }
    outClasses.push({ name: id, mapped: id, super: null, interfaces: supers, access: ACC_INTERFACE | ACC_ABSTRACT, fields, methods });
}

// ---------------------------------------------------------------- what the glue needs
//
// A client object reaches JavaScript as one JS object, its mirror (glue.ts): for a class extending a
// runtime class (`GameShell extends Applet`) a subclass of that runtime class, made by the `super()`
// call; for any other class a plain mirror, made on first use. Mirrors follow the Java class
// hierarchy, and carry what JavaScript touches: the methods the runtime may call (overrides of
// runtime members), and the members the JS-side modules use (boot.ts, $jni.ts, $reflection.ts,
// $classpath.ts): property accesses, constructors, and the members the JNI and reflection tables
// name by string. A method goes on every mirror whose class declares it, so a call from JavaScript
// dispatches as a virtual call would.

/** Member names a runtime class or interface (and its supertypes) declares. */
function runtimeMemberNames(decl: ts.ClassLikeDeclaration | ts.InterfaceDeclaration): Set<string> {
    const sym = decl.name ? checker.getSymbolAtLocation(decl.name) : undefined;
    const names = new Set<string>();
    if (!sym) return names;
    const type = checker.getDeclaredTypeOfSymbol(sym);
    for (const p of checker.getPropertiesOfType(type)) names.add(p.name);
    return names;
}

interface MirrorMethod {
    name: string;
    export: string;
    params: string[];
    ret: string;
    async: boolean;
    static: boolean;
    /** Of two overloads (overloadGuard): a first argument not a number goes to `super`'s. */
    guard?: boolean;
}
interface MirrorField {
    name: string;
    desc: string;
    static: boolean;
    get: string;
    set: string;
    /** A `$fin` field: in the object's bag. */
    bag?: boolean;
}
interface Mirror {
    class: string;
    /** The TypeScript class name, which the JS-side modules use. */
    name: string;
    /** The client superclass. */
    super: string | null;
    /** The runtime superclass, for a class that directly extends one (a peer). */
    extends: string | null;
    abstract: boolean;
    /** JVM names of the interfaces it implements (`markInterfaces`). */
    marks: string[];
    fields: MirrorField[];
    methods: MirrorMethod[];
    /** `$new` factories (`<class>.$new(params)L<class>;`) for the constructors JavaScript calls. */
    news: string[];
}

const mirrors = new Map<string, Mirror>();
for (const [id, cls] of clientClasses) {
    const sup = superClassDecl(cls);
    const marks: string[] = [];
    for (const mem of cls.members) {
        if (!ts.isClassStaticBlockDeclaration(mem)) continue;
        for (const st of mem.body.statements) {
            if (ts.isExpressionStatement(st) && ts.isCallExpression(st.expression) && st.expression.expression.getText() === 'markInterfaces') {
                for (const a of st.expression.arguments.slice(1)) if (ts.isStringLiteral(a)) marks.push(a.text);
            }
        }
    }
    mirrors.set(id, {
        class: id,
        // the module's own runtime classes (tools/wasm/runtime) may share a name with the client's
        name: id.startsWith('$wasm/') ? `$wasm_${cls.name!.text}` : cls.name!.text,
        super: sup && clientClasses.has(sup.id) ? sup.id : null,
        extends: sup && !clientClasses.has(sup.id) ? sup.id : null,
        abstract: hasMod(cls, ts.SyntaxKind.AbstractKeyword),
        marks,
        fields: [],
        methods: [],
        news: [],
    });
}

/** Client classes below `id` (any depth). */
const subclassesOf = new Map<string, string[]>();
for (const [id, m] of mirrors) {
    for (let s = m.super; s; s = mirrors.get(s)?.super ?? null) {
        let list = subclassesOf.get(s);
        if (!list) subclassesOf.set(s, (list = []));
        list.push(id);
    }
}

function declaredMethod(id: string, name: string): ts.MethodDeclaration | undefined {
    return clientClasses.get(id)?.members.find((m): m is ts.MethodDeclaration => ts.isMethodDeclaration(m) && ts.isIdentifier(m.name) && m.name.text === name && !!m.body);
}

function addMethod(id: string, decl: ts.MethodDeclaration) {
    const m = mirrors.get(id)!;
    const name = (decl.name as ts.Identifier).text;
    const isStatic = hasMod(decl, ts.SyntaxKind.StaticKeyword);
    if (m.methods.some((x) => x.name === name && x.static === isStatic)) return;
    const sig = methodSig(decl);
    // a method of two overloads (overloadGuard): the override; the mirror passes the other's calls
    // to the runtime's method, as the guard does
    const og = overloadGuard(decl);
    const params = og ? og.num : sig.params;
    const exp = `${id}.${name}(${params.map(desc).join('')})${desc(sig.ret)}`;
    exportsWanted.add(exp);
    m.methods.push({ name, export: exp, params: params.map(desc), ret: desc(sig.ret), async: hasMod(decl, ts.SyntaxKind.AsyncKeyword), static: isStatic, ...(og ? { guard: true } : {}) });
}

/** JavaScript calls method `name` of class `id`: on `id` and on each subclass that overrides it. */
function needMethod(id: string, name: string, isStatic: boolean) {
    // the class declaring it, `id` or an ancestor
    let owner: string | null = id;
    let decl: ts.MethodDeclaration | undefined;
    while (owner && !(decl = declaredMethod(owner, name))) owner = mirrors.get(owner)?.super ?? null;
    if (!owner || !decl) return;
    addMethod(owner, decl);
    if (isStatic) return;
    for (const s of subclassesOf.get(owner) ?? []) {
        const d = declaredMethod(s, name);
        if (d && !hasMod(d, ts.SyntaxKind.StaticKeyword)) addMethod(s, d);
    }
}

/** JavaScript reads or writes field `name` of class `id` (declared there or in an ancestor). */
function needField(id: string, name: string) {
    for (let owner: string | null = id; owner; owner = mirrors.get(owner)?.super ?? null) {
        const cls = clientClasses.get(owner)!;
        const fin = finFields(cls);
        let jt: JT | null = null;
        let isStatic = false;
        if (fin?.has(name)) jt = jtOfTypeNode(fin.get(name)) ?? T.O;
        else {
            const pd = cls.members.find((m): m is ts.PropertyDeclaration => ts.isPropertyDeclaration(m) && ts.isIdentifier(m.name) && m.name.text === name);
            if (pd) {
                const f = fieldInfo(pd);
                jt = f.jt;
                isStatic = f.isStatic;
            }
        }
        if (!jt) continue;
        const m = mirrors.get(owner)!;
        if (m.fields.some((f) => f.name === name)) return;
        const d = desc(jt);
        const [g, s] = isStatic ? [`$get_${name}`, `$set_${name}`] : [`$jget_${name}`, `$jset_${name}`];
        m.fields.push({ name, desc: d, static: isStatic, get: `${owner}.${g}()${d}`, set: `${owner}.${s}(${d})V`, ...(fin?.has(name) ? { bag: true } : {}) });
        return;
    }
}

/** The client class a class-valued expression names (`Foo` in `registerJniClass(Foo, ...)`). */
function clientClassOf(e: ts.Expression): string | null {
    const d = classDeclOfSymbol(resolveSymbol(e));
    const id = d && classIdOf(d);
    return id && clientClasses.has(id) ? id : null;
}

// overrides of runtime members: the runtime calls them (java.lang.Object's on any class: string
// concatenation calls toString, runtime collections hashCode and equals)
/** The members of the runtime interfaces among `types`, and of those a client interface extends. */
function runtimeInterfaceNames(types: readonly ts.ExpressionWithTypeArguments[], names: Set<string>, seen: Set<ts.Node>) {
    for (const t of types) {
        const d = classDeclOfSymbol(resolveSymbol(t.expression));
        if (!d || seen.has(d)) continue;
        seen.add(d);
        if (!isClientType(classIdOf(d))) {
            for (const n of runtimeMemberNames(d)) names.add(n);
        } else if (ts.isInterfaceDeclaration(d)) {
            // `interface VarContainer extends Iterable<VarValue>`: the runtime calls iterator()
            runtimeInterfaceNames(d.heritageClauses?.find((h) => h.token === ts.SyntaxKind.ExtendsKeyword)?.types ?? [], names, seen);
        }
    }
}
for (const [id, cls] of clientClasses) {
    const names = new Set<string>(['toString', 'hashCode', 'equals']);
    const seen = new Set<ts.Node>();
    const chain: ts.ClassDeclaration[] = [];
    for (let cur: ts.ClassDeclaration | undefined = cls; cur; ) {
        chain.push(cur);
        runtimeInterfaceNames(cur.heritageClauses?.find((h) => h.token === ts.SyntaxKind.ImplementsKeyword)?.types ?? [], names, seen);
        const sup = superClassDecl(cur);
        if (!sup) break;
        if (!clientClasses.has(sup.id)) {
            for (const n of runtimeMemberNames(sup.decl)) names.add(n);
            break;
        }
        cur = clientClasses.get(sup.id);
    }
    if (names.size === 0) continue;
    // the class's own methods, then those it inherits from client superclasses (its mirror
    // answers for them: `class B extends A implements Iterable`, A declaring iterator())
    const have = new Set<string>();
    for (const cur of chain) {
        for (const mem of cur.members) {
            if (!ts.isMethodDeclaration(mem) || !ts.isIdentifier(mem.name) || !mem.body) continue;
            if (hasMod(mem, ts.SyntaxKind.StaticKeyword) || hasMod(mem, ts.SyntaxKind.PrivateKeyword) || !names.has(mem.name.text)) continue;
            if (have.has(mem.name.text)) continue;
            have.add(mem.name.text);
            addMethod(cur === cls ? id : classIdOf(cur), mem);
        }
    }
}

/** `$new` factories JavaScript calls with fewer arguments than the constructor has: its defaults. */
const newDefaults = new Map<string, { sd: ts.ConstructorDeclaration; cdesc: string }>();

// the JS-side modules
const jsSideFiles = program.getSourceFiles().filter((sf) => JS_SIDE.includes(relModule(sf.fileName)));
for (const sf of jsSideFiles) {
    const visit = (n: ts.Node) => {
        if (ts.isNewExpression(n)) {
            const decl = classDeclOfSymbol(resolveSymbol(n.expression));
            const id = decl && classIdOf(decl);
            if (id && clientClasses.has(id)) {
                const cdesc = ctorDescFor(decl as ts.ClassDeclaration, n);
                let exp = `${id}.$new${cdesc.replace(/\)V$/, `)L${id};`)}`;
                // `new BASType()` (the reflection tables) of `constructor(arg0: int = 0)`: a factory
                // taking the arguments given, the module filling in the defaults
                const given = n.arguments?.length ?? 0;
                const sd = checker.getResolvedSignature(n)?.declaration;
                if (sd && ts.isConstructorDeclaration(sd) && sd.body && sd.parameters.length > given) {
                    const ps = methodSig(sd).params.slice(0, given).map(desc).join('');
                    exp = `${id}.$new(${ps})L${id};`;
                    newDefaults.set(exp, { sd, cdesc });
                }
                const m = mirrors.get(id)!;
                if (!m.news.includes(exp)) m.news.push(exp);
            }
        }
        if (ts.isPropertyAccessExpression(n)) {
            const d = resolveSymbol(n.name)?.declarations?.[0];
            if (d && isClientFile(d.getSourceFile().fileName) && d.parent && ts.isClassDeclaration(d.parent)) {
                const owner = classIdOf(d.parent);
                if (ts.isPropertyDeclaration(d) || ts.isGetAccessorDeclaration(d) || ts.isSetAccessorDeclaration(d)) needField(owner, n.name.text);
                else if (ts.isMethodDeclaration(d)) needMethod(owner, n.name.text, hasMod(d, ts.SyntaxKind.StaticKeyword));
            }
        }
        if (ts.isCallExpression(n)) {
            const callee = n.expression.getText();
            // registerJniClass(Foo, 'jvm', { fields, methods, staticFields, staticMethods })
            if (callee === 'registerJniClass' && n.arguments.length >= 3 && ts.isObjectLiteralExpression(n.arguments[2])) {
                const id = clientClassOf(n.arguments[0]);
                if (id) {
                    for (const p of n.arguments[2].properties) {
                        if (!ts.isPropertyAssignment(p) || !ts.isObjectLiteralExpression(p.initializer)) continue;
                        const kind = p.name.getText();
                        for (const e of p.initializer.properties) {
                            if (!ts.isPropertyAssignment(e)) continue;
                            const v = e.initializer;
                            const prop = ts.isStringLiteral(v) ? v.text : ts.isArrayLiteralExpression(v) && v.elements[0] && ts.isStringLiteral(v.elements[0]) ? v.elements[0].text : null;
                            if (!prop) continue;
                            if (kind === 'fields' || kind === 'staticFields') needField(id, prop);
                            else needMethod(id, prop, kind === 'staticMethods');
                        }
                    }
                }
            }
            // Class.describe(Foo, 'jvm', { fields: [[name, prop, descriptor, encoding, modifiers]], ... })
            if (callee === 'Class.describe' && n.arguments.length >= 3 && ts.isObjectLiteralExpression(n.arguments[2])) {
                const id = clientClassOf(n.arguments[0]);
                const fields = n.arguments[2].properties.find((p): p is ts.PropertyAssignment => ts.isPropertyAssignment(p) && p.name.getText() === 'fields');
                if (id && fields && ts.isArrayLiteralExpression(fields.initializer)) {
                    for (const f of fields.initializer.elements) {
                        if (ts.isArrayLiteralExpression(f) && f.elements[1] && ts.isStringLiteral(f.elements[1])) needField(id, f.elements[1].text);
                    }
                }
            }
        }
        ts.forEachChild(n, visit);
    };
    visit(sf);
}

// Methods the client calls by reflection: Method.invoke finds them on the object's mirror by the name
// the client looked up (Class.getMethod), which is all that shows the mirror needs them (the
// signlink's `listmodes`, `enter`, `movemouse`). The name may reach the lookup through a variable,
// so any string constant of a file that looks methods up counts. (Not finalize: the JDK's own.)
for (const sf of program.getSourceFiles()) {
    if (!isClientFile(sf.fileName) || JS_SIDE.includes(relModule(sf.fileName))) continue;
    const strings = new Set<string>();
    let looksUp = false;
    const visit = (n: ts.Node) => {
        if (ts.isStringLiteral(n)) strings.add(n.text);
        else if (!looksUp && ts.isCallExpression(n) && ts.isPropertyAccessExpression(n.expression) && ['getMethod', 'getDeclaredMethod'].includes(n.expression.name.text)) {
            const decl = checker.getResolvedSignature(n)?.declaration;
            looksUp = !!decl && methodOwner(decl).id === 'java/lang/Class#Class';
        }
        ts.forEachChild(n, visit);
    };
    visit(sf);
    if (!looksUp) continue;
    strings.delete('finalize');
    for (const id of clientClasses.keys()) {
        if (id.startsWith('$wasm/')) continue;
        for (const name of strings) {
            const decl = declaredMethod(id, name);
            if (decl && !hasMod(decl, ts.SyntaxKind.StaticKeyword)) needMethod(id, name, false);
        }
    }
}

/** The client interfaces' runtime tokens: `export const Foo = interfaceToken<Foo>('jvm')`. */
const interfaceTokens: Array<{ class: string; name: string; token: string }> = [];
for (const [id, decl] of clientInterfaces) {
    for (const st of decl.getSourceFile().statements) {
        if (!ts.isVariableStatement(st)) continue;
        for (const d of st.declarationList.declarations) {
            const init = d.initializer;
            if (ts.isIdentifier(d.name) && d.name.text === decl.name.text && init && ts.isCallExpression(init) && init.expression.getText() === 'interfaceToken' && init.arguments[0] && ts.isStringLiteral(init.arguments[0])) {
                interfaceTokens.push({ class: id, name: decl.name.text, token: init.arguments[0].text });
            }
        }
    }
}

// the accessors and factories, as methods of their classes
const slotParam = (slot: number, jt: JT) => ({ slot, field_type: fieldType(jt), ir_type: irType(jt) });
const localOf = (slot: number, jt: JT) => ({ Local: [{ slot, bucket: bucket(jt) }, irType(jt)] });
for (const m of mirrors.values()) {
    const out = outClasses.find((c) => c.name === m.class)!;
    const raw = (name: string, descriptor: string, isStatic: boolean, params: unknown[], body: unknown[]): OutMethod => ({
        name,
        descriptor,
        access: isStatic ? ACC_STATIC : 0,
        mapped: null,
        params,
        locals: [],
        stack_regs: [],
        body,
        optimized: false,
    });
    for (const f of m.fields) {
        const jt = jtOfDesc(f.desc);
        const field = memberRef(f.bag ? finBagId(m.class) : m.class, f.name, f.desc);
        const self = f.bag ? finBagOf(m.class, { This: m.class }) : { This: m.class };
        const g = f.get.slice(m.class.length + 1, f.get.indexOf('('));
        const s = f.set.slice(m.class.length + 1, f.set.indexOf('('));
        if (out.methods.some((x) => x.name === g)) continue;
        if (f.static) {
            out.methods.push(raw(g, `()${f.desc}`, true, [], [{ Return: { GetStatic: { field, ty: irType(jt) } } }]));
            out.methods.push(raw(s, `(${f.desc})V`, true, [slotParam(0, jt)], [{ Ir: { PutStatic: { field, value: localOf(0, jt) } } }, { Return: null }]));
        } else {
            out.methods.push(raw(g, `()${f.desc}`, false, [], [{ Return: { GetField: { field, receiver: self, ty: irType(jt) } } }]));
            out.methods.push(raw(s, `(${f.desc})V`, false, [slotParam(1, jt)], [{ Ir: { PutField: { field, receiver: self, value: localOf(1, jt) } } }, { Return: null }]));
        }
        exportsWanted.add(f.get);
        exportsWanted.add(f.set);
    }
    for (const exp of m.news) {
        const d = exp.slice(exp.indexOf('$new') + 4);
        const short = newDefaults.get(exp);
        if (short) {
            // the given parameters, then the constructor's defaults (lowered as a client call's are)
            const { sd, cdesc } = short;
            const all = methodSig(sd).params;
            const given = sd.parameters.slice(0, jvmParamDescs(d.replace(/\)L.*;$/, ')V')).length);
            out.methods.push(
                lowerMethod(clientClasses.get(m.class)!, m.class, sd, {
                    name: '$new',
                    isStatic: true,
                    params: given,
                    ret: { k: 'R', c: m.class },
                    body: (lm) => {
                        const args: unknown[] = given.map((p) => lm.localExpr(lm.locals.get(checker.getSymbolAtLocation(p.name)!)!));
                        lm.fillDefaults(sd, args, all);
                        return [{ Return: { NewObject: { class: m.class, ctor_desc: cdesc, args } } }];
                    },
                }),
            );
            exportsWanted.add(exp);
            continue;
        }
        const ctorDesc = d.replace(/\)L.*;$/, ')V');
        const ps = jvmParamDescs(ctorDesc).map(jtOfDesc);
        out.methods.push(
            raw('$new', d, true, ps.map((p, i) => slotParam(i, p)), [{ Return: { NewObject: { class: m.class, ctor_desc: ctorDesc, args: ps.map((p, i) => localOf(i, p)) } } }]),
        );
        exportsWanted.add(exp);
    }
}

// Bridges for interface methods a class has only under fewer parameters. TypeScript cannot
// overload, so the decompiler names one of two same-name Java methods otherwise (647's
// Sw3dSurface: its native dispose(Z)V, NativeResource's, is dispose_ZV beside dispose()V). A JS
// call of the interface's dispose(false) runs dispose(), the extra argument dropped; the module's
// interface dispatch found no dispose(Z)V and trapped (in Sw3dSurface's finalizer). A bridge
// dispose(Z)V calling dispose() does what the TypeScript does.
{
    const byName = new Map(outClasses.map((c) => [c.name, c]));
    const ifaceMethods = (iid: string, seen: Set<string>): OutMethod[] => {
        const c = byName.get(iid);
        if (!c || seen.has(iid)) return [];
        seen.add(iid);
        return [...c.methods, ...c.interfaces.flatMap((s) => ifaceMethods(s, seen))];
    };
    const find = (cls: string, pred: (m: OutMethod) => boolean): { owner: string; m: OutMethod } | null => {
        for (let x: string | null = cls; x; x = byName.get(x)?.super ?? null) {
            const m = byName.get(x)?.methods.find(pred);
            if (m) return { owner: x, m };
        }
        return null;
    };
    const retOf = (d: string) => d.slice(d.indexOf(')') + 1);
    for (const id of clientClasses.keys()) {
        const out = byName.get(id)!;
        const seen = new Set<string>();
        const wanted: OutMethod[] = [];
        for (let x: string | null = id; x; x = byName.get(x)?.super ?? null) {
            for (const iid of byName.get(x)?.interfaces ?? []) wanted.push(...ifaceMethods(iid, seen));
        }
        for (const im of wanted) {
            if (find(id, (m) => m.name === im.name && m.descriptor === im.descriptor)) continue;
            const ip = jvmParamDescs(im.descriptor);
            const shorter = find(id, (m) => {
                if (m.name !== im.name || (m.access & ACC_STATIC) !== 0 || m.body === null || retOf(m.descriptor) !== retOf(im.descriptor)) return false;
                const sp = jvmParamDescs(m.descriptor);
                return sp.length < ip.length && sp.every((d, i) => d === ip[i]);
            });
            if (!shorter || out.methods.some((m) => m.name === im.name && m.descriptor === im.descriptor)) continue;
            const ps = ip.map(jtOfDesc);
            const ret = jtOfDesc(retOf(im.descriptor));
            const n = jvmParamDescs(shorter.m.descriptor).length;
            const call = { Invoke: { kind: 'Virtual', method: memberRef(shorter.owner, shorter.m.name, shorter.m.descriptor), receiver: { This: id }, args: ps.slice(0, n).map((p, i) => localOf(1 + i, p)), ret_ty: irType(ret) } };
            out.methods.push({
                name: im.name,
                descriptor: im.descriptor,
                access: 0,
                mapped: null,
                params: ps.map((p, i) => slotParam(1 + i, p)),
                locals: [],
                stack_regs: [],
                body: ret.k === 'V' ? [{ Ir: { Expr: call } }, { Return: null }] : [{ Return: call }],
                optimized: false,
            });
        }
    }
}

// `$fin.run(k, bag)`: the glue's FinalizationRegistry, once an object with a finalizer is collected,
// with the number of its class and its `$fin` bag. As ObjectOps.trackFinalizerStandIn does, a
// stand-in of the class (no constructor run) gets the bag, and its `finalize()` runs.
if (finClasses.length > 0) {
    const k = localOf(0, T.I);
    const bagArg = localOf(1, T.O);
    const locals: unknown[] = [];
    const body: unknown[] = [];
    const byName = new Map(outClasses.map((c) => [c.name, c]));
    const extendsClass = (c: string, ancestor: string) => {
        for (let x: string | null = c; x; x = byName.get(x)?.super ?? null) if (x === ancestor) return true;
        return false;
    };
    // an abstract class has no vtable of its own: its stand-in is one of its concrete subclasses,
    // as the TypeScript stand-in has the collected object's own prototype
    const concrete = (cls: string): string | null => {
        if ((byName.get(cls)!.access & ACC_ABSTRACT) === 0) return cls;
        return outClasses.find((c) => (c.access & (ACC_ABSTRACT | ACC_INTERFACE)) === 0 && extendsClass(c.name, cls))?.name ?? null;
    };
    finClasses.forEach((cls, i) => {
        const hasFinalize = byName.get(cls)?.methods.some((x) => x.name === 'finalize' && x.descriptor === '()V' && x.body !== null);
        if (!hasFinalize) {
            warn(`${cls}: a finalizer tracker without finalize()V`);
            return;
        }
        const made = concrete(cls);
        // nothing makes an object of it: nothing to finalize
        if (made === null) return;
        const standIn: JT = { k: 'R', c: cls };
        const slot = 2 + i;
        locals.push([{ slot, bucket: bucket(standIn) }, irType(standIn)]);
        body.push({
            If: {
                cond: { IntCmp: { op: 'Eq', lhs: k, rhs: I(i) } },
                then_body: [
                    { Ir: { AssignLocal: { dst: { slot, bucket: bucket(standIn) }, value: { Alloc: made } } } },
                    { Ir: { PutField: { field: memberRef(cls, '$fin', desc(finBagJT(cls))), receiver: localOf(slot, standIn), value: { CheckCast: { expr: bagArg, target: irType(finBagJT(cls)) } } } } },
                    { Ir: { Expr: { Invoke: { kind: 'Special', method: memberRef(cls, 'finalize', '()V'), receiver: localOf(slot, standIn), args: [], ret_ty: 'Void' } } } },
                    { Return: null },
                ],
                else_body: [],
            },
        });
    });
    body.push({ Return: null });
    outClasses.push({
        name: '$fin',
        mapped: null,
        super: null,
        interfaces: [],
        access: 0,
        fields: [],
        methods: [{ name: 'run', descriptor: '(ILjava/lang/Object;)V', access: ACC_STATIC, mapped: null, params: [slotParam(0, T.I), slotParam(1, T.O)], locals, stack_regs: [], body, optimized: false }],
    });
    exportsWanted.add('$fin.run(ILjava/lang/Object;)V');
}

// The module's java.nio (tools/wasm/runtime/java/nio) has Buffer and std's buffers (ByteBuffer,
// ShortBuffer, IntBuffer, FloatBuffer, CharBuffer, LongBuffer, DoubleBuffer): a client using a
// buffer class std adds later would have it under a Buffer of the module's, which cannot be. Port
// the class to tools/wasm/runtime/java/nio first.
if (clientClasses.has('$wasm/java/nio/Buffer')) {
    const stray = [...new Set([...externals.values()].filter((x) => x.module.startsWith('java/nio/') && x.symbol.endsWith('Buffer')).map((x) => x.symbol))];
    if (stray.length) throw new Error(`the client uses java.nio's ${stray.join(', ')}, which tools/wasm/runtime/java/nio has no port of`);
    // a runtime member taking one of the module's buffers (JOGL's GL) gets a std buffer standing in
    // for it: the glue reads the buffer through Buffer's `cross` statics (glue.ts nioIn)
    const nio = (d: string) => /^L\$wasm\/java\/nio\/(Byte|Short|Int|Float|Char|Long|Double)?Buffer;$/.test(d);
    if ([...externals.values()].some((x) => x.params.some(nio) || nio(x.ret) || (x.symbol === 'jaggl/opengl' && x.params.includes('Ljava/lang/Object;')))) {
        const B = 'L$wasm/java/nio/Buffer;';
        for (const [name, d] of [
            ['crossKind', 'I'], ['crossArray', 'Ljava/lang/Object;'], ['crossBase', 'I'], ['crossBigEndian', 'Z'], ['crossCapacity', 'I'],
            ['crossReadOnly', 'Z'], ['crossPosition', 'I'], ['crossLimit', 'I'],
        ]) exportsWanted.add(`$wasm/java/nio/Buffer.${name}(${B})${d}`);
        exportsWanted.add(`$wasm/java/nio/Buffer.crossSetPosition(${B}I)V`);
        exportsWanted.add(`$wasm/java/nio/Buffer.crossSetLimit(${B}I)V`);
    }
}

// The runtime classes and interfaces a client object can be an instance of: the runtime
// superclasses of client classes and the runtime interfaces they (or their client interfaces)
// implement, with all of theirs. A value of any other runtime type is never a client object, so
// the glue passes it as it is, without looking for a mirror (JOGL's GL, thousands of calls a frame).
const runtimeSupers = new Set<string>();
{
    const seen = new Set<ts.Declaration>();
    const visit = (decl: ts.ClassLikeDeclaration | ts.InterfaceDeclaration): void => {
        if (seen.has(decl)) return;
        seen.add(decl);
        for (const clause of decl.heritageClauses ?? []) {
            for (const t of clause.types) {
                for (const d of resolveSymbol(t.expression)?.declarations ?? []) {
                    if (!ts.isClassDeclaration(d) && !ts.isClassExpression(d) && !ts.isInterfaceDeclaration(d)) continue;
                    const id = classIdOf(d);
                    if (!clientClasses.has(id) && !clientInterfaces.has(id)) runtimeSupers.add(id);
                    visit(d);
                }
            }
        }
    };
    for (const decl of clientClasses.values()) visit(decl);
    for (const decl of clientInterfaces.values()) visit(decl);
    // and the runtime interfaces a client class implements only by its JVM name (markInterfaces:
    // java/lang/Comparable), found as the std module of that name (or under natives/)
    const stdFiles = new Map<string, ts.SourceFile>();
    for (const sf of program.getSourceFiles()) if (isStdFile(sf.fileName)) stdFiles.set(relModule(sf.fileName).slice('std/'.length), sf);
    for (const m of mirrors.values()) {
        for (const mark of m.marks) {
            const sf = stdFiles.get(mark) ?? stdFiles.get(`natives/${mark}`);
            const name = mark.split('/').pop();
            for (const st of sf?.statements ?? []) {
                if ((ts.isClassDeclaration(st) || ts.isInterfaceDeclaration(st)) && st.name?.text === name) {
                    runtimeSupers.add(classIdOf(st));
                    visit(st);
                }
            }
        }
    }
}

// the module's SoftReference: java.lang.Runtime.gc() trims its pins too (through the glue)
if (clientClasses.has('$wasm/java/lang/ref/SoftReference')) exportsWanted.add('$wasm/java/lang/ref/SoftReference.trimPinned(D)V');

// Exported: only what the glue calls (mirror methods, fields and constructors, spawned and deferred
// methods, all added above). Every other method stays internal, so wasm-opt may inline,
// specialize or drop it.

// a string with a lone surrogate (not valid UTF-8, so not a Rust string) goes marked, its UTF-16
// units outside ASCII as `\uXXXX` text; glue.ts decodes it
const LONE_SURROGATE = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;
const keepSurrogates = (_k: string, v: unknown) =>
    typeof v === 'string' && LONE_SURROGATE.test(v)
        ? '\u0002' + v.replace(/\\/g, '\\u005c').replace(/[\u0080-\uffff]/g, (c) => '\\u' + c.charCodeAt(0).toString(16).padStart(4, '0'))
        : v;
// The runtime modules the client's TypeScript imports as values: the WasmGC build runs them too,
// as the TypeScript build does, for what they register (sun.misc.Unsafe's `theUnsafe` field hook,
// which the client finds by reflection though the module calls none of Unsafe's members).
const stdModules = new Set<string>();
for (const sf of program.getSourceFiles()) {
    if (!isClientFile(sf.fileName)) continue;
    for (const st of sf.statements) {
        if (!ts.isImportDeclaration(st) || st.importClause?.isTypeOnly) continue;
        const target = checker.getSymbolAtLocation(st.moduleSpecifier)?.declarations?.[0]?.getSourceFile();
        if (!target || !isStdFile(target.fileName)) continue;
        const named = st.importClause?.namedBindings;
        const values = !st.importClause || st.importClause.name || (named && (ts.isNamespaceImport(named) || named.elements.some((x) => !x.isTypeOnly)));
        if (values) stdModules.add(relModule(target.fileName).slice('std/'.length));
    }
}
const json = JSON.stringify({ classes: outClasses, field_inits: [], externals: [...externals.values()], exports: [...exportsWanted], mirrors: [...mirrors.values()], interfaces: interfaceTokens, jsModules: jsSideFiles.map((sf) => relModule(sf.fileName)).filter((m) => m !== 'boot'), stdModules: [...stdModules].sort(), finClasses, runtimeSupers: [...runtimeSupers].sort() }, keepSurrogates, 0).replace(
    new RegExp(`"${LONG_MARK.replace('\u0001', '\\\\u0001')}(-?\\d+)"`, 'g'),
    '$1',
);
writeFileSync(outPath, json);
console.error(`frontend: ${outClasses.length} classes, ${outClasses.reduce((n, c) => n + c.methods.length, 0)} methods, ${externals.size} runtime members`);
const sorted = [...warnings].sort((a, b) => b[1] - a[1]);
const shown = process.env.FE_ALL ? sorted.length : 60;
for (const [w, n] of sorted.slice(0, shown)) console.error(`  ${String(n).padStart(4)}x ${w}  (first at ${warnedAt.get(w)})`);
if (sorted.length > shown) console.error(`  ... ${sorted.length - shown} more`);
void ACC_INTERFACE;
