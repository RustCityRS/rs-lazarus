// Copied by rs-lazarus from its std/src/gpu/gl/GlslTranslator.ts into the RuneScape 3 (rev 802)
// client (built 2014-03-20), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// GLSL 1.10 vertex and fragment shaders translated to WGSL, for programs with a vertex shader on indexed
// draws (TranslatedProgram.ts). Host code, not a Java port.
//
// A shader is parsed to a syntax tree and generated with its types known, so GLSL's conveniences that WGSL
// lacks come out right: swizzle assignment, scalar arguments to vector built-ins, vector equality, the
// stpq/rgba component names, matrix and vector constructors. The fixed-function state GLSL exposes
// (gl_ModelViewMatrix, gl_TextureMatrix, gl_Fog, gl_LightSource, ...) reads the per-model transform, the
// uniform block or registers the program packs from GL state, and user uniforms live in the program's
// registers (u.regs), so setting one re-uploads data, not a shader.
//
// Supported: the preprocessor's #define (object-like), #undef and conditionals; main() with if/else, for,
// while and do loops; the GLSL 1.10 built-in functions; uniform floats, vectors, ints, bools, matrices and
// arrays of them; sampler2D/3D/Cube/2DRect uniforms; varyings of float and vector types; structs and global
// variables (what HLSL-to-GLSL compilers emit), and value functions with local declarations and a final return.
// Not supported (a compile error the client falls back from): out parameters, function overloading,
// function-like macros, texture lookups under fragment control flow
// that depends on more than uniforms, gl_FragCoord and gl_FrontFacing.

import type GlState from '../GlState';
import { ShaderStage, PROGRAM_REGISTERS, type ProgramInput, SamplerDimension, type TranslatedProgram } from '../TranslatedProgram';

export class GlslError extends Error {
}

// ---- tokens -------------------------------------------------------------------------------------

const enum TokenKind {
    Identifier,
    Number,
    Operator,
    End,
}

const enum ExpressionKind {
    Number,
    Boolean,
    Identifier,
    Call,
    Member,
    Index,
    Unary,
    Binary,
    Ternary,
    Assignment,
    Step,
}

const enum StepDirection {
    Increment,
    Decrement,
}

const enum JumpKind {
    Discard,
    Break,
    Continue,
    Return,
}

const enum StatementKind {
    Declaration,
    Expression,
    Block,
    If,
    For,
    While,
    Do,
    Jump,
}

interface Token {
    readonly kind: TokenKind;
    readonly text: string;
}

const OPERATORS = ['<<=', '>>=', '++', '--', '+=', '-=', '*=', '/=', '==', '!=', '<=', '>=', '&&', '||', '^^', '<<', '>>', '+', '-', '*', '/', '%', '<', '>', '=', '!', '?', ':', '.', ',', ';', '(', ')', '[', ']', '{', '}', '&', '|', '^', '~'];

/** The preprocessor: object-like macros and conditionals (#version, #extension and #pragma pass). */
function preprocess(source: string): string {
    const defines = new Map<string, string>();
    const expand = (line: string): string => {
        for (let depth = 0; depth < 32; depth++) {
            let changed = false;
            line = line.replace(/\b[A-Za-z_][A-Za-z0-9_]*\b/g, word => {
                const value = defines.get(word);
                if (value === undefined) return word;
                changed = true;
                return value;
            });
            if (!changed) return line;
        }
        throw new GlslError('recursive macro');
    };
    const evaluate = (expr: string): boolean => {
        let e = expr.replace(/\bdefined\s*\(\s*(\w+)\s*\)|\bdefined\s+(\w+)/g, (_all, a: string, b: string) => (defines.has(a ?? b) ? '1' : '0'));
        e = expand(e).replace(/\b[A-Za-z_]\w*\b/g, '0');
        if (!/^[\d\s()!&|=<>+\-*/%.]*$/.test(e)) throw new GlslError('unsupported #if ' + expr);
        return Boolean(new Function('return (' + (e.trim() || '0') + ');')());
    };
    // Each conditional: whether its lines are kept, whether a branch was taken, whether its parent keeps lines.
    const stack: { active: boolean; taken: boolean; parent: boolean }[] = [];
    const active = () => stack.length === 0 || stack[stack.length - 1].active;
    const out: string[] = [];
    // Comments go first, line breaks kept; continued lines join.
    const text = source.replace(/\/\*[\s\S]*?\*\//g, c => c.replace(/[^\n]/g, ' ')).replace(/\/\/[^\n]*/g, '').replace(/\\\r?\n/g, '');
    for (const line of text.split('\n')) {
        const d = /^\s*#\s*(\w*)\s*(.*)$/.exec(line);
        if (d === null) {
            out.push(active() ? expand(line) : '');
            continue;
        }
        const [, directive, rest] = d;
        out.push('');
        switch (directive) {
            case 'define': {
                if (!active()) break;
                const m = /^(\w+)(\()?\s*(.*)$/.exec(rest);
                if (m === null) throw new GlslError('bad #define');
                if (m[2] !== undefined) throw new GlslError('function-like macro ' + m[1]);
                defines.set(m[1], m[3].trim());
                break;
            }
            case 'undef':
                if (active()) defines.delete(rest.trim());
                break;
            case 'ifdef':
            case 'ifndef':
            case 'if': {
                const parent = active();
                const value = directive === 'if' ? parent && evaluate(rest) : defines.has(rest.trim()) === (directive === 'ifdef');
                stack.push({ active: parent && value, taken: parent && value, parent });
                break;
            }
            case 'elif': {
                const top = stack[stack.length - 1];
                if (top === undefined) throw new GlslError('#elif without #if');
                top.active = top.parent && !top.taken && evaluate(rest);
                top.taken ||= top.active;
                break;
            }
            case 'else': {
                const top = stack[stack.length - 1];
                if (top === undefined) throw new GlslError('#else without #if');
                top.active = top.parent && !top.taken;
                top.taken = true;
                break;
            }
            case 'endif':
                if (stack.pop() === undefined) throw new GlslError('#endif without #if');
                break;
            case 'version':
            case 'extension':
            case 'pragma':
            case 'line':
            case '':
                break;
            case 'error':
                if (active()) throw new GlslError('#error ' + rest);
                break;
            default:
                throw new GlslError('unsupported #' + directive);
        }
    }
    if (stack.length !== 0) throw new GlslError('#if without #endif');
    return out.join('\n');
}

function tokenize(source: string): Token[] {
    const text = preprocess(source);
    const tokens: Token[] = [];
    let i = 0;
    while (i < text.length) {
        const c = text[i];
        if (/\s/.test(c)) {
            i++;
            continue;
        }
        const rest = text.slice(i);
        let m = /^(?:\d+\.\d*|\.\d+|\d+)(?:[eE][+-]?\d+)?[fF]?/.exec(rest);
        if (m !== null && /[\d.]/.test(c)) {
            tokens.push({ kind: TokenKind.Number, text: m[0].replace(/[fF]$/, '') });
            i += m[0].length;
            continue;
        }
        m = /^[A-Za-z_][A-Za-z0-9_]*/.exec(rest);
        if (m !== null) {
            tokens.push({ kind: TokenKind.Identifier, text: m[0] });
            i += m[0].length;
            continue;
        }
        const op = OPERATORS.find(o => rest.startsWith(o));
        if (op === undefined) throw new GlslError('unexpected character ' + JSON.stringify(c));
        tokens.push({ kind: TokenKind.Operator, text: op });
        i += op.length;
    }
    tokens.push({ kind: TokenKind.End, text: '' });
    return tokens;
}

// ---- syntax -------------------------------------------------------------------------------------

type Expr =
    | { kind: ExpressionKind.Number; text: string; float: boolean }
    | { kind: ExpressionKind.Boolean; value: boolean }
    | { kind: ExpressionKind.Identifier; name: string }
    | { kind: ExpressionKind.Call; name: string; args: Expr[] }
    | { kind: ExpressionKind.Member; object: Expr; name: string }
    | { kind: ExpressionKind.Index; object: Expr; index: Expr }
    | { kind: ExpressionKind.Unary; op: string; operand: Expr }
    | { kind: ExpressionKind.Binary; op: string; left: Expr; right: Expr }
    | { kind: ExpressionKind.Ternary; cond: Expr; a: Expr; b: Expr }
    | { kind: ExpressionKind.Assignment; op: string; target: Expr; value: Expr }
    | { kind: ExpressionKind.Step; direction: StepDirection; target: Expr };

interface Declarator {
    readonly name: string;
    readonly size?: number;
    readonly init?: Expr;
}

/** GLSL 1.20 constant conditions. Samplers in discarded shader variants do not become active uniforms. */
function constantCondition(expr: Expr): boolean | undefined {
    if (expr.kind === ExpressionKind.Boolean) return expr.value;
    if (expr.kind === ExpressionKind.Unary && expr.op === '!') {
        const value = constantCondition(expr.operand);
        return value === undefined ? undefined : !value;
    }
    if (expr.kind !== ExpressionKind.Binary) return undefined;
    if (expr.op === '&&' || expr.op === '||') {
        const left = constantCondition(expr.left);
        if (left === undefined) return undefined;
        return expr.op === '&&' ? left && constantCondition(expr.right) : left || constantCondition(expr.right);
    }
    if (expr.left.kind !== ExpressionKind.Number || expr.right.kind !== ExpressionKind.Number) return undefined;
    const a = expr.left.float ? Math.fround(Number(expr.left.text)) : Number(expr.left.text);
    const b = expr.right.float ? Math.fround(Number(expr.right.text)) : Number(expr.right.text);
    switch (expr.op) {
        case '==': return a === b;
        case '!=': return a !== b;
        case '<': return a < b;
        case '<=': return a <= b;
        case '>': return a > b;
        case '>=': return a >= b;
        default: return undefined;
    }
}

type Stmt =
    | { kind: StatementKind.Declaration; type: string; constant: boolean; names: Declarator[] }
    | { kind: StatementKind.Expression; expr: Expr }
    | { kind: StatementKind.Block; body: Stmt[] }
    | { kind: StatementKind.If; cond: Expr; then: Stmt; otherwise: Stmt | null }
    | { kind: StatementKind.For; init: Stmt | null; cond: Expr | null; step: Expr | null; body: Stmt }
    | { kind: StatementKind.While; cond: Expr; body: Stmt }
    | { kind: StatementKind.Do; body: Stmt; cond: Expr }
    | { kind: StatementKind.Jump; what: JumpKind };

const TYPES = new Set(['void', 'float', 'int', 'bool', 'vec2', 'vec3', 'vec4', 'ivec2', 'ivec3', 'ivec4', 'bvec2', 'bvec3', 'bvec4', 'mat2', 'mat3', 'mat4', 'sampler1D', 'sampler2D', 'sampler3D', 'samplerCube', 'sampler2DRect']);
const QUALIFIERS = new Set(['uniform', 'varying', 'attribute', 'const', 'lowp', 'mediump', 'highp', 'invariant', 'in']);

/** A top-level declaration. */
const enum StorageQualifier {
    Uniform,
    Varying,
    Attribute,
    Const,
    Global,
}

interface Global {
    /** 'global': a plain global variable, private to the shader. */
    readonly qualifier: StorageQualifier;
    readonly type: string;
    readonly name: string;
    readonly size?: number;
    readonly init?: Expr;
}

interface ValueFunction {
    readonly name: string;
    readonly type: string;
    readonly parameters: readonly { name: string; type: string }[];
    readonly locals: readonly Stmt[];
    readonly result: Expr;
}

/** A parsed shader's module declarations and main(). */
export interface GlslShader {
    readonly stage: ShaderStage;
    readonly globals: readonly Global[];
    /** Struct types, by their type name ('struct:<WGSL name>'). */
    readonly structs: ReadonlyMap<string, readonly { name: string; type: string }[]>;
    readonly functions: readonly ValueFunction[];
    readonly main: readonly Stmt[];
}

class Parser {
    private pos = 0;
    // Struct types by GLSL name: their type name ('struct:<WGSL name>') and fields.
    private readonly structs = new Map<string, { type: string; fields: { name: string; type: string }[] }>();
    private prefix = '';
    private static readonly LEVELS: string[][] = [['||'], ['^^'], ['&&'], ['==', '!='], ['<', '>', '<=', '>='], ['+', '-'], ['*', '/']];

    constructor(private readonly tokens: Token[]) {
    }

    private isType(text: string): boolean {
        return TYPES.has(text) || this.structs.has(text);
    }

    /** A type as the generator names it: struct types become 'struct:<WGSL name>'. */
    private type(): string {
        const name = this.identifier();
        const struct = this.structs.get(name);
        if (struct !== undefined) {
            return struct.type;
        }
        if (!TYPES.has(name)) {
            throw new GlslError('unsupported type ' + name);
        }
        return name;
    }

    private struct(): void {
        this.expect('struct');
        const name = this.identifier();
        const fields: { name: string; type: string }[] = [];
        this.expect('{');
        while (!this.accept('}')) {
            const type = this.type();
            do {
                const field = this.identifier();
                if (this.peek().text === '[') {
                    throw new GlslError('array field ' + field);
                }
                fields.push({ name: field, type });
            } while (this.accept(','));
            this.expect(';');
        }
        this.structs.set(name, { type: 'struct:st' + this.prefix + '_' + name, fields });
    }

    private peek(offset = 0): Token {
        return this.tokens[Math.min(this.pos + offset, this.tokens.length - 1)];
    }

    private next(): Token {
        return this.tokens[this.pos++];
    }

    private accept(text: string): boolean {
        if (this.peek().text === text && this.peek().kind !== TokenKind.End) {
            this.pos++;
            return true;
        }
        return false;
    }

    private expect(text: string): void {
        if (!this.accept(text)) {
            throw new GlslError('expected ' + text + ' at ' + JSON.stringify(this.peek().text));
        }
    }

    private identifier(): string {
        const t = this.next();
        if (t.kind !== TokenKind.Identifier) {
            throw new GlslError('expected a name at ' + JSON.stringify(t.text));
        }
        return t.text;
    }

    shader(stage: ShaderStage): GlslShader {
        this.prefix = stage === ShaderStage.Vertex ? 'v' : 'f';
        const globals: Global[] = [];
        const functions: ValueFunction[] = [];
        let main: Stmt[] | null = null;
        while (this.peek().kind !== TokenKind.End) {
            if (this.accept(';')) {
                continue;
            }
            if (this.peek().text === 'precision') {
                while (!this.accept(';')) {
                    this.next();
                }
                continue;
            }
            if (this.peek().text === 'struct') {
                this.struct();
                if (this.peek().text !== ';') {
                    throw new GlslError('declare variables of a struct type apart from it');
                }
                continue;
            }
            let qualifier = StorageQualifier.Global;
            while (QUALIFIERS.has(this.peek().text)) {
                const q = this.next().text;
                switch (q) {
                    case 'uniform':
                        qualifier = StorageQualifier.Uniform;
                        break;
                    case 'varying':
                        qualifier = StorageQualifier.Varying;
                        break;
                    case 'attribute':
                        qualifier = StorageQualifier.Attribute;
                        break;
                    case 'const':
                        qualifier = StorageQualifier.Const;
                        break;
                }
            }
            const type = this.type();
            const name = this.identifier();
            if (this.accept('(')) {
                if (name !== 'main') {
                    functions.push(this.valueFunction(name, type));
                    continue;
                }
                if (type !== 'void') throw new GlslError('main() must return void');
                this.accept('void');
                this.expect(')');
                main = this.blockBody();
                continue;
            }
            if (qualifier === StorageQualifier.Attribute && (stage !== ShaderStage.Vertex || !/^(float|vec[234]|mat[234])$/.test(type))) {
                throw new GlslError('invalid attribute ' + name);
            }
            let current = name;
            for (;;) {
                let size: number | undefined;
                if (this.accept('[')) {
                    const n = this.next();
                    if (n.kind !== TokenKind.Number) {
                        throw new GlslError('array size of ' + current);
                    }
                    size = Number(n.text);
                    this.expect(']');
                }
                const init = this.accept('=') ? this.assignment() : undefined;
                if (qualifier === StorageQualifier.Global && (size !== undefined || init !== undefined)) {
                    throw new GlslError('global ' + current + ': only plain globals are supported');
                }
                if (qualifier === StorageQualifier.Attribute && (size !== undefined || init !== undefined)) {
                    throw new GlslError('invalid attribute ' + current);
                }
                globals.push({ qualifier, type, name: current, size, init });
                if (!this.accept(',')) {
                    break;
                }
                current = this.identifier();
            }
            this.expect(';');
        }
        if (main === null) {
            throw new GlslError('no main()');
        }
        const structs = new Map([...this.structs.values()].map(s => [s.type, s.fields] as const));
        return { stage, globals, structs, main, functions };
    }

    /** GLSL value functions used for colour lookup coordinates. Parameters and locals are read by value. */
    private valueFunction(name: string, type: string): ValueFunction {
        const parameters: { name: string; type: string }[] = [];
        if (type === 'void') throw new GlslError('expected a value function: ' + name);
        if (this.peek().text !== ')' && !this.accept('void')) {
            do {
                while (this.accept('const') || this.accept('in')) {
                    // Both qualifiers allow reading the parameter by value.
                }
                const parameterType = this.type();
                const parameter = this.identifier();
                if (parameters.some(p => p.name === parameter)) throw new GlslError('duplicate parameter ' + parameter);
                parameters.push({ name: parameter, type: parameterType });
            } while (this.accept(','));
        }
        this.expect(')');
        this.expect('{');
        const locals: Stmt[] = [];
        while (!this.accept('return')) {
            const local = this.statement();
            if (local.kind !== StatementKind.Declaration || local.names.some(d => d.init === undefined)) {
                throw new GlslError('expected an initialized local or a final return in ' + name);
            }
            locals.push(local);
        }
        const result = this.expression();
        this.expect(';');
        this.expect('}');
        return { name, type, parameters, locals, result };
    }

    private blockBody(): Stmt[] {
        this.expect('{');
        const body: Stmt[] = [];
        while (!this.accept('}')) {
            if (this.peek().kind === TokenKind.End) {
                throw new GlslError('unterminated block');
            }
            body.push(this.statement());
        }
        return body;
    }

    private statement(): Stmt {
        const t = this.peek();
        if (t.text === '{') {
            return { kind: StatementKind.Block, body: this.blockBody() };
        }
        if (t.text === ';') {
            this.next();
            return { kind: StatementKind.Block, body: [] };
        }
        if (t.text === 'if') {
            this.next();
            this.expect('(');
            const cond = this.expression();
            this.expect(')');
            const then = this.statement();
            const otherwise = this.accept('else') ? this.statement() : null;
            return { kind: StatementKind.If, cond, then, otherwise };
        }
        if (t.text === 'for') {
            this.next();
            this.expect('(');
            const init = this.accept(';') ? null : this.simpleStatement();
            const cond = this.peek().text === ';' ? null : this.expression();
            this.expect(';');
            const step = this.peek().text === ')' ? null : this.expression();
            this.expect(')');
            return { kind: StatementKind.For, init, cond, step, body: this.statement() };
        }
        if (t.text === 'while') {
            this.next();
            this.expect('(');
            const cond = this.expression();
            this.expect(')');
            return { kind: StatementKind.While, cond, body: this.statement() };
        }
        if (t.text === 'do') {
            this.next();
            const body = this.statement();
            this.expect('while');
            this.expect('(');
            const cond = this.expression();
            this.expect(')');
            this.expect(';');
            return { kind: StatementKind.Do, body, cond };
        }
        let jump: JumpKind;
        switch (t.text) {
            case 'discard':
                jump = JumpKind.Discard;
                break;
            case 'break':
                jump = JumpKind.Break;
                break;
            case 'continue':
                jump = JumpKind.Continue;
                break;
            case 'return':
                jump = JumpKind.Return;
                break;
            default:
                return this.simpleStatement();
        }
        this.next();
        if (jump === JumpKind.Return && this.peek().text !== ';') {
            throw new GlslError('main() returns no value');
        }
        this.expect(';');
        return { kind: StatementKind.Jump, what: jump };
    }

    /** A declaration or expression statement, with its ';'. */
    private simpleStatement(): Stmt {
        let constant = false;
        while (QUALIFIERS.has(this.peek().text)) {
            if (this.next().text === 'const') {
                constant = true;
            }
        }
        if (this.peek().kind === TokenKind.Identifier && this.isType(this.peek().text) && this.peek(1).kind === TokenKind.Identifier) {
            const type = this.type();
            const names: Declarator[] = [];
            do {
                const name = this.identifier();
                let size: number | undefined;
                if (this.accept('[')) {
                    size = Number(this.next().text);
                    this.expect(']');
                }
                names.push({ name, size, init: this.accept('=') ? this.assignment() : undefined });
            } while (this.accept(','));
            this.expect(';');
            return { kind: StatementKind.Declaration, type, constant, names };
        }
        const expr = this.expression();
        this.expect(';');
        return { kind: StatementKind.Expression, expr };
    }

    expression(): Expr {
        let e = this.assignment();
        while (this.peek().text === ',') {
            throw new GlslError('the comma operator is not supported');
        }
        return e;
    }

    private assignment(): Expr {
        const target = this.ternary();
        const op = this.peek().text;
        if (op === '=' || op === '+=' || op === '-=' || op === '*=' || op === '/=') {
            this.next();
            return { kind: ExpressionKind.Assignment, op, target, value: this.assignment() };
        }
        return target;
    }

    private ternary(): Expr {
        const cond = this.binary(0);
        if (!this.accept('?')) {
            return cond;
        }
        const a = this.assignment();
        this.expect(':');
        return { kind: ExpressionKind.Ternary, cond, a, b: this.assignment() };
    }

    private binary(level: number): Expr {
        if (level >= Parser.LEVELS.length) {
            return this.unary();
        }
        let left = this.binary(level + 1);
        while (Parser.LEVELS[level].includes(this.peek().text) && this.peek().kind === TokenKind.Operator) {
            const op = this.next().text;
            left = { kind: ExpressionKind.Binary, op, left, right: this.binary(level + 1) };
        }
        return left;
    }

    private unary(): Expr {
        const t = this.peek();
        if (t.kind === TokenKind.Operator && (t.text === '-' || t.text === '+' || t.text === '!')) {
            this.next();
            return { kind: ExpressionKind.Unary, op: t.text, operand: this.unary() };
        }
        if (t.kind === TokenKind.Operator && (t.text === '++' || t.text === '--')) {
            this.next();
            return { kind: ExpressionKind.Step, direction: t.text === '++' ? StepDirection.Increment : StepDirection.Decrement, target: this.unary() };
        }
        return this.postfix();
    }

    private postfix(): Expr {
        let e = this.primary();
        for (;;) {
            if (this.accept('.')) {
                e = { kind: ExpressionKind.Member, object: e, name: this.identifier() };
            } else if (this.accept('[')) {
                e = { kind: ExpressionKind.Index, object: e, index: this.expression() };
                this.expect(']');
            } else if (this.peek().text === '++' || this.peek().text === '--') {
                e = { kind: ExpressionKind.Step, direction: this.next().text === '++' ? StepDirection.Increment : StepDirection.Decrement, target: e };
            } else {
                return e;
            }
        }
    }

    private primary(): Expr {
        const t = this.next();
        if (t.kind === TokenKind.Number) {
            return { kind: ExpressionKind.Number, text: t.text, float: /[.eE]/.test(t.text) };
        }
        if (t.text === '(') {
            const e = this.expression();
            this.expect(')');
            return e;
        }
        if (t.kind === TokenKind.Identifier) {
            if (t.text === 'true' || t.text === 'false') {
                return { kind: ExpressionKind.Boolean, value: t.text === 'true' };
            }
            if (this.accept('(')) {
                const args: Expr[] = [];
                if (!this.accept(')')) {
                    do {
                        args.push(this.assignment());
                    }
                    while (this.accept(','));
                    this.expect(')');
                }
                if (args.length === 1 && args[0].kind === ExpressionKind.Identifier && args[0].name === 'void') {
                    args.length = 0;
                }
                return { kind: ExpressionKind.Call, name: t.text, args };
            }
            return { kind: ExpressionKind.Identifier, name: t.text };
        }
        throw new GlslError('unexpected ' + JSON.stringify(t.text));
    }
}

/** Parses one shader. Throws GlslError. */
export function parseGlsl(source: string, stage: ShaderStage): GlslShader {
    return new Parser(tokenize(source)).shader(stage);
}

// ---- types --------------------------------------------------------------------------------------

function size(type: string): number {
    const m = /^[ib]?vec([234])$/.exec(type);
    if (m !== null) return Number(m[1]);
    return type === 'float' || type === 'int' || type === 'bool' ? 1 : 0;
}

function scalar(type: string): string {
    if (type.startsWith('ivec') || type === 'int') return 'int';
    if (type.startsWith('bvec') || type === 'bool') return 'bool';
    return 'float';
}

function vector(scalarType: string, n: number): string {
    if (n === 1) return scalarType;
    return (scalarType === 'int' ? 'i' : scalarType === 'bool' ? 'b' : '') + 'vec' + n;
}

function isMatrix(type: string): boolean {
    return /^mat[234]$/.test(type);
}

function wgslType(type: string): string {
    if (type.startsWith('struct:')) return type.slice(7);
    if (type === 'float') return 'f32';
    if (type === 'int') return 'i32';
    if (type === 'bool') return 'bool';
    const m = /^([ib]?)vec([234])$/.exec(type);
    if (m !== null) return 'vec' + m[2] + (m[1] === 'i' ? 'i' : m[1] === 'b' ? '<bool>' : 'f');
    const mat = /^mat([234])$/.exec(type);
    if (mat !== null) return 'mat' + mat[1] + 'x' + mat[1] + 'f';
    throw new GlslError('no WGSL type for ' + type);
}

// ---- built-in state -----------------------------------------------------------------------------

type Pack = (s: GlState, out: Float32Array, at: number) => void;

const LIGHT_FIELDS: Record<string, [number, string]> = {
    ambient: [0, ''],
    diffuse: [1, ''],
    specular: [2, ''],
    position: [3, ''],
    halfVector: [4, ''],
    spotDirection: [5, '.xyz'],
    spotExponent: [5, '.w'],
    spotCutoff: [6, '.x'],
    spotCosCutoff: [6, '.y'],
    constantAttenuation: [6, '.z'],
    linearAttenuation: [6, '.w'],
    quadraticAttenuation: [7, '.x'],
};
const LIGHT_TYPES: Record<string, string> = { spotDirection: 'vec3', spotExponent: 'float', spotCutoff: 'float', spotCosCutoff: 'float', constantAttenuation: 'float', linearAttenuation: 'float', quadraticAttenuation: 'float' };

function packLight(s: GlState, n: number, out: Float32Array, at: number): void {
    const l = s.lights[n];
    out.set(l.ambient, at);
    out.set(l.diffuse, at + 4);
    out.set(l.specular, at + 8);
    out.set(l.position, at + 12);
    const len = Math.hypot(l.position[0], l.position[1], l.position[2]) || 1;
    const h = [l.position[0] / len, l.position[1] / len, l.position[2] / len + 1];
    const hl = Math.hypot(h[0], h[1], h[2]) || 1;
    out.set([h[0] / hl, h[1] / hl, h[2] / hl, 1], at + 16);
    out.set([l.spotDirection[0], l.spotDirection[1], l.spotDirection[2], l.spotExponent], at + 20);
    out.set([l.spotCutoff, Math.cos((l.spotCutoff * Math.PI) / 180), l.constantAttenuation, l.linearAttenuation], at + 24);
    out.set([l.quadraticAttenuation, 0, 0, 0], at + 28);
}

// ---- generation -----------------------------------------------------------------------------------

/** A typed WGSL expression. */
interface Value {
    readonly code: string;
    readonly type: string;
    /** Whether it can be assigned (a variable, component or element of one). */
    readonly lvalue?: boolean;
    /** The sampler uniform an expression names. */
    readonly sampler?: string;
    /** A constant integer, for indices. */
    readonly constant?: number;
}

// Float and vector kinds equal the component count accepted by glUniform*fv.
export const enum UniformKind {
    Other,
    Float = 1,
    Vec2,
    Vec3,
    Vec4,
    Sampler2D,
    Sampler3D,
    SamplerCube,
}

const uniformKinds = new Map<string, UniformKind>([
    ['float', UniformKind.Float],
    ['vec2', UniformKind.Vec2],
    ['vec3', UniformKind.Vec3],
    ['vec4', UniformKind.Vec4],
    ['sampler2D', UniformKind.Sampler2D],
    ['sampler2DRect', UniformKind.Sampler2D],
    ['sampler3D', UniformKind.Sampler3D],
    ['samplerCube', UniformKind.SamplerCube],
]);

export function uniformKind(type: string): UniformKind {
    return uniformKinds.get(type) ?? UniformKind.Other;
}

/** A uniform of the linked program: its location is its index in `uniforms`. */
export interface GlslUniform {
    readonly name: string;
    readonly type: string;
    readonly kind: UniformKind;
    readonly size: number;
    readonly array: boolean;
    /** First register (non-samplers). */
    readonly register: number;
}

const SAMPLER_DIMENSION: Record<string, SamplerDimension> = { sampler2D: SamplerDimension.TwoD, sampler2DRect: SamplerDimension.TwoD, sampler3D: SamplerDimension.ThreeD, samplerCube: SamplerDimension.Cube };

class Generator {
    readonly inputs = new Map<string, ProgramInput>();
    private readonly packs: { register: number; count: number; pack: Pack }[] = [];
    private readonly stateRegisters = new Map<string, number>();
    private nextRegister: number;
    normalMatrix = false;
    private serial = 0;
    private scopes: Map<string, string>[] = [];
    private stage: ShaderStage = ShaderStage.Vertex;
    /** Depth of control flow whose condition is not uniform (WGSL samples textures only under uniform flow). */
    private controlDepth = 0;
    private readonly helpers = new Set<string>();
    private readonly stageFunctions = new Map<string, ValueFunction>();
    private functionCode = '';
    private inValueFunction = false;
    private usesSink = false;

    constructor(
        private readonly uniforms: ReadonlyMap<string, GlslUniform>,
        private readonly attributeTypes: ReadonlyMap<string, string>,
        private readonly varyings: ReadonlyMap<string, string>,
        private readonly constants: ReadonlyMap<string, string>,
        firstRegister: number,
        /** Each stage's plain globals, by name: their type. */
        private readonly privates: ReadonlyMap<ShaderStage, ReadonlyMap<string, string>>,
        /** Struct types: their fields. */
        private readonly structs: ReadonlyMap<string, readonly { name: string; type: string }[]>,
        private readonly immediate: boolean
    ) {
        this.nextRegister = firstRegister;
    }

    helperCode(): string {
        let code = '';
        if (this.helpers.has('mod')) {
            code += 'fn glslModF(x: f32, y: f32) -> f32 { return x - y * floor(x / y); }\n';
        }
        return code + this.functionCode;
    }

    packFunction(): ((s: GlState, out: Float32Array) => void) | undefined {
        if (this.packs.length === 0) {
            return undefined;
        }
        const packs = this.packs;
        return (s, out) => {
            for (const { register, pack } of packs) {
                pack(s, out, register * 4);
            }
        };
    }

    private stateRegister(key: string, count: number, pack: Pack): number {
        let register = this.stateRegisters.get(key);
        if (register === undefined) {
            if (this.nextRegister + count > PROGRAM_REGISTERS) {
                throw new GlslError('too many uniforms');
            }
            register = this.nextRegister;
            this.nextRegister += count;
            this.stateRegisters.set(key, register);
            this.packs.push({ register, count, pack });
        }
        return register;
    }

    private input(name: string, slot: number, fallback: string): string {
        let input = this.inputs.get(name);
        if (input === undefined) {
            input = { name: 'gl_in_' + name, slot, fallback };
            this.inputs.set(name, input);
        }
        return input.name;
    }

    // ---- statements

    generate(shader: GlslShader): string {
        this.stage = shader.stage;
        this.stageFunctions.clear();
        for (const fn of shader.functions) {
            if (this.stageFunctions.has(fn.name)) throw new GlslError('overloaded function ' + fn.name);
            this.functionCode += this.generateFunction(fn);
            this.stageFunctions.set(fn.name, fn);
        }
        this.scopes = [new Map()];
        this.usesSink = false;
        // HLSL-to-GLSL compilers end main() with a return.
        const main = [...shader.main];
        while (main.length > 0) {
            const last = main[main.length - 1];
            if (last.kind !== StatementKind.Jump || last.what !== JumpKind.Return) {
                break;
            }
            main.pop();
        }
        const body = main.map(s => this.statement(s)).join('');
        return (this.usesSink ? 'var glslSink = vec4f(0.0);\n' : '') + body;
    }

    /** GLSL function arguments and local names are independent of main and of the other shader stage. */
    private generateFunction(fn: ValueFunction): string {
        const scope = new Map<string, string>();
        const parameters = fn.parameters.map((p, i) => {
            const parameter = 'arg' + i;
            scope.set(p.name, parameter + '\u0000' + p.type + '\u0000c');
            return parameter + ': ' + wgslType(p.type);
        });
        this.scopes = [scope];
        this.inValueFunction = true;
        const locals = fn.locals.map(s => this.statement(s)).join('');
        const result = this.convert(this.expr(fn.result), fn.type);
        this.inValueFunction = false;
        return 'fn ' + this.functionName(fn.name) + '(' + parameters.join(', ') + ') -> ' + wgslType(fn.type)
            + ' {\n' + locals + 'return ' + result.code + ';\n}\n';
    }

    private functionName(name: string): string {
        return (this.stage === ShaderStage.Vertex ? 'glv_' : 'glf_') + name;
    }

    private statement(s: Stmt): string {
        switch (s.kind) {
            case StatementKind.Declaration: {
                let out = '';
                for (const d of s.names) {
                    if (d.size !== undefined) {
                        throw new GlslError('local arrays are not supported (' + d.name + ')');
                    }
                    const name = 'l_' + d.name + '_' + this.serial++;
                    const type = wgslType(s.type);
                    let init = '';
                    if (d.init !== undefined) {
                        init = ' = ' + this.convert(this.expr(d.init), s.type).code;
                    }
                    out += (s.constant ? 'let ' : 'var ') + name + ': ' + type + (init === '' && s.constant ? ' = ' + type + '()' : init) + ';\n';
                    this.scopes[this.scopes.length - 1].set(d.name, name + '\u0000' + s.type + '\u0000' + (s.constant ? 'c' : 'v'));
                }
                return out;
            }
            case StatementKind.Expression:
                return this.exprStatement(s.expr);
            case StatementKind.Block: {
                this.scopes.push(new Map());
                const body = s.body.map(b => this.statement(b)).join('');
                this.scopes.pop();
                return '{\n' + body + '}\n';
            }
            case StatementKind.If: {
                const value = constantCondition(s.cond);
                if (value !== undefined) {
                    const branch = value ? s.then : s.otherwise;
                    return branch ? this.scoped(branch) + '\n' : '';
                }
                const cond = this.convert(this.expr(s.cond), 'bool').code;
                const varying = this.uniform(s.cond) ? 0 : 1;
                this.controlDepth += varying;
                const then = this.scoped(s.then);
                const otherwise = s.otherwise === null ? '' : ' else ' + this.scoped(s.otherwise);
                this.controlDepth -= varying;
                return 'if (' + cond + ') ' + then + otherwise + '\n';
            }
            case StatementKind.For: {
                this.scopes.push(new Map());
                const init = s.init === null ? '' : this.statement(s.init).trim().replace(/;$/, '');
                const cond = s.cond === null ? '' : this.convert(this.expr(s.cond), 'bool').code;
                const step = s.step === null ? '' : this.exprStatement(s.step).trim().replace(/;$/, '');
                this.controlDepth++;
                const body = this.scoped(s.body);
                this.controlDepth--;
                this.scopes.pop();
                if (/[{}\n]/.test(init) || /[{}\n]/.test(step)) {
                    throw new GlslError('unsupported for loop header');
                }
                return 'for (' + init + '; ' + cond + '; ' + step + ') ' + body + '\n';
            }
            case StatementKind.While: {
                const cond = this.convert(this.expr(s.cond), 'bool').code;
                this.controlDepth++;
                const body = this.scoped(s.body);
                this.controlDepth--;
                return 'while (' + cond + ') ' + body + '\n';
            }
            case StatementKind.Do: {
                this.controlDepth++;
                const body = this.scoped(s.body);
                const cond = this.convert(this.expr(s.cond), 'bool').code;
                this.controlDepth--;
                return 'loop {\n' + body + 'continuing { break if !(' + cond + '); }\n}\n';
            }
            case StatementKind.Jump:
                if (s.what === JumpKind.Discard) {
                    if (this.stage !== ShaderStage.Fragment) {
                        throw new GlslError('discard in a vertex shader');
                    }
                    return 'discard;\n';
                }
                if (s.what === JumpKind.Return) {
                    throw new GlslError('return in main() is not supported');
                }
                return s.what === JumpKind.Break ? 'break;\n' : 'continue;\n';
        }
    }

    /** Whether an expression reads only constants and uniforms. */
    private uniform(e: Expr): boolean {
        switch (e.kind) {
            case ExpressionKind.Number:
            case ExpressionKind.Boolean:
                return true;
            case ExpressionKind.Identifier:
                return this.lookup(e.name) === null && (this.uniforms.has(e.name) || this.constants.has(e.name));
            case ExpressionKind.Member:
                return this.uniform(e.object);
            case ExpressionKind.Index:
                return this.uniform(e.object) && this.uniform(e.index);
            case ExpressionKind.Unary:
                return this.uniform(e.operand);
            case ExpressionKind.Binary:
                return this.uniform(e.left) && this.uniform(e.right);
            case ExpressionKind.Ternary:
                return this.uniform(e.cond) && this.uniform(e.a) && this.uniform(e.b);
            case ExpressionKind.Call:
                return !/^texture/.test(e.name) && e.args.every(a => this.uniform(a));
            default:
                return false;
        }
    }

    private scoped(s: Stmt): string {
        this.scopes.push(new Map());
        const body = this.statement(s);
        this.scopes.pop();
        return s.kind === StatementKind.Block ? body.trim() : '{\n' + body + '}';
    }

    private exprStatement(e: Expr): string {
        if (e.kind === ExpressionKind.Assignment) {
            return this.assignment(e.target, e.op, e.value);
        }
        if (e.kind === ExpressionKind.Step) {
            return this.assignment(e.target, e.direction === StepDirection.Increment ? '+=' : '-=', { kind: ExpressionKind.Number, text: '1', float: false });
        }
        return '_ = ' + this.expr(e).code + ';\n';
    }

    private assignment(targetExpr: Expr, op: string, valueExpr: Expr): string {
        const target = this.expr(targetExpr);
        if (!target.lvalue) {
            throw new GlslError('cannot assign to ' + target.code);
        }
        let value = this.expr(valueExpr);
        if (op !== '=') {
            value = this.binaryValue(op[0], target, value);
        }
        value = this.convert(value, target.type);
        // WGSL assigns one component at a time: a.xy = v becomes a.x = v.x; a.y = v.y.
        const swizzle = /^(.*)\.([xyzw]{2,4})$/.exec(target.code);
        if (swizzle !== null) {
            const t = 'x' + this.serial++;
            let out = '{ let ' + t + ' = ' + value.code + ';';
            [...swizzle[2]].forEach((c, i) => (out += ' ' + swizzle[1] + '.' + c + ' = ' + t + '.' + 'xyzw'[i] + ';'));
            return out + ' }\n';
        }
        return target.code + ' = ' + value.code + ';\n';
    }

    // ---- expressions

    private lookup(name: string): Value | null {
        for (let i = this.scopes.length - 1; i >= 0; i--) {
            const entry = this.scopes[i].get(name);
            if (entry !== undefined) {
                const [code, type, kind] = entry.split('\u0000');
                return { code, type, lvalue: kind === 'v' };
            }
        }
        return null;
    }

    private ident(name: string): Value {
        const local = this.lookup(name);
        if (local !== null) {
            return local;
        }
        if (this.inValueFunction && !this.constants.has(name)) {
            throw new GlslError('value function references nonlocal ' + name);
        }
        const global = this.privates.get(this.stage)?.get(name);
        if (global !== undefined) {
            return { code: 'gp' + (this.stage === ShaderStage.Vertex ? 'v' : 'f') + '_' + name, type: global, lvalue: true };
        }
        const varying = this.varyings.get(name);
        if (varying !== undefined) {
            return this.stage === ShaderStage.Vertex ? { code: 'vary_' + name, type: varying, lvalue: true } : { code: 'v.vary_' + name, type: varying };
        }
        const constant = this.constants.get(name);
        if (constant !== undefined) {
            return { code: 'g_' + name, type: constant };
        }
        const uniform = this.uniforms.get(name);
        if (uniform !== undefined) {
            if (uniform.array) {
                return { code: '\u0001' + name, type: uniform.type + '[]' };
            }
            return this.uniformValue(uniform, uniform.register + '');
        }
        const attribute = this.stage === ShaderStage.Vertex ? this.attributeTypes.get(name) : undefined;
        if (attribute !== undefined) {
            const width = attribute === 'float' ? 1 : Number(attribute.at(-1));
            const columns = isMatrix(attribute) ? width : 1;
            const components = ['', 'x', 'xy', 'xyz', 'xyzw'][width];
            const inputs = Array.from({ length: columns }, (_, i) =>
                this.input('attr_' + name + '_' + i, -2, 'vec4f(0.0,0.0,0.0,1.0)') + '.' + components);
            return { code: columns > 1 ? wgslType(attribute) + '(' + inputs.join(', ') + ')' : inputs[0], type: attribute };
        }
        return this.builtin(name);
    }

    /** A uniform (or uniform array element at register expression `at`) as a value. */
    private uniformValue(uniform: GlslUniform, at: string): Value {
        const type = uniform.type;
        if (SAMPLER_DIMENSION[type] !== undefined) {
            return { code: uniform.name, type, sampler: uniform.name };
        }
        const r = 'u.regs[' + at + ']';
        if (isMatrix(type)) {
            const n = Number(type[3]);
            const columns = Array.from({ length: n }, (_, i) => 'u.regs[' + at + ' + ' + i + ']' + (n === 4 ? '' : '.' + 'xyz'.slice(0, n)));
            return { code: wgslType(type) + '(' + columns.join(', ') + ')', type };
        }
        const n = size(type);
        const swz = n === 1 ? '.x' : n === 4 ? '' : '.' + 'xyzw'.slice(0, n);
        if (scalar(type) === 'int') {
            return { code: wgslType(type) + '(' + r + swz + ')', type };
        }
        if (scalar(type) === 'bool') {
            return { code: '(' + r + swz + ' != ' + (n === 1 ? '0.0' : 'vec' + n + 'f(0.0)') + ')', type };
        }
        return { code: r + swz, type };
    }

    private builtin(name: string): Value {
        if (this.immediate && name !== 'gl_TexCoord' && name !== 'gl_Color' && name !== 'gl_FragColor' && name !== 'gl_FragData') {
            throw new GlslError('unsupported immediate fragment input ' + name);
        }
        if (this.inValueFunction) throw new GlslError('value function references built-in state ' + name);
        const vertex = this.stage === ShaderStage.Vertex;
        switch (name) {
            case 'gl_Vertex':
                if (vertex) {
                    return { code: this.input('vertex', 0, 'vec4f(0.0, 0.0, 0.0, 1.0)'), type: 'vec4' };
                }
                break;
            case 'gl_Color':
                return vertex ? { code: this.input('color', 1, 'u.currentColor'), type: 'vec4' } : { code: 'v.color', type: 'vec4' };
            case 'gl_SecondaryColor':
                return vertex ? { code: 'vec4f(0.0, 0.0, 0.0, 1.0)', type: 'vec4' } : { code: 'v.specular', type: 'vec4' };
            case 'gl_Normal':
                if (vertex) {
                    return { code: this.input('normal', 2, 'vec4f(u.currentNormal.xyz, 1.0)') + '.xyz', type: 'vec3' };
                }
                break;
            case 'gl_FogCoord':
                if (vertex) {
                    return { code: '0.0', type: 'float' };
                }
                break;
            case 'gl_Position':
                if (vertex) {
                    return { code: 'oPos', type: 'vec4', lvalue: true };
                }
                break;
            case 'gl_FrontColor':
                if (vertex) {
                    return { code: 'oD0', type: 'vec4', lvalue: true };
                }
                break;
            case 'gl_FrontSecondaryColor':
                if (vertex) {
                    return { code: 'oD1', type: 'vec4', lvalue: true };
                }
                break;
            case 'gl_BackColor':
            case 'gl_BackSecondaryColor':
            case 'gl_ClipVertex':
                // Not drawn (no two-sided lighting, no user clip planes): written to a sink.
                if (vertex) {
                    this.usesSink = true;
                    return { code: 'glslSink', type: 'vec4', lvalue: true };
                }
                break;
            case 'gl_PointSize':
                if (vertex) {
                    return { code: 'oPts.x', type: 'float', lvalue: true };
                }
                break;
            case 'gl_FogFragCoord':
                return vertex ? { code: 'oFog.x', type: 'float', lvalue: true } : { code: 'v.fog', type: 'float' };
            case 'gl_TexCoord':
                return { code: '\u0002', type: 'vec4[]' };
            case 'gl_FragColor':
                if (!vertex) {
                    return { code: 'outColor', type: 'vec4', lvalue: true };
                }
                break;
            case 'gl_FragData':
                if (!vertex) {
                    return { code: '\u0003', type: 'vec4[]' };
                }
                break;
            case 'gl_ModelViewMatrix':
                return { code: 't.modelview', type: 'mat4' };
            case 'gl_ProjectionMatrix':
                return { code: 'u.projection', type: 'mat4' };
            case 'gl_ModelViewProjectionMatrix':
                return { code: '(u.projection * t.modelview)', type: 'mat4' };
            case 'gl_ModelViewMatrixTranspose':
                return { code: 'transpose(t.modelview)', type: 'mat4' };
            case 'gl_ModelViewMatrixInverse':
                this.normalMatrix = true;
                return { code: 'transpose(t.normalMatrix)', type: 'mat4' };
            case 'gl_ModelViewMatrixInverseTranspose':
                this.normalMatrix = true;
                return { code: 't.normalMatrix', type: 'mat4' };
            case 'gl_NormalMatrix':
                this.normalMatrix = true;
                return { code: 'mat3x3f(t.normalMatrix[0].xyz, t.normalMatrix[1].xyz, t.normalMatrix[2].xyz)', type: 'mat3' };
            case 'gl_TextureMatrix':
                return { code: '\u0004', type: 'mat4[]' };
            case 'gl_LightSource':
                return { code: '\u0005', type: 'gl_LightSourceParameters[]' };
            case 'gl_Fog': {
                const r = this.stateRegister('fog', 2, (s, out, at) => {
                    out.set(s.fog.color, at);
                    out.set([s.fog.density, s.fog.start, s.fog.end, 1 / (s.fog.end - s.fog.start)], at + 4);
                });
                return { code: '\u0006' + r, type: 'gl_FogParameters' };
            }
            case 'gl_LightModel': {
                const r = this.stateRegister('lightmodel', 1, (s, out, at) => out.set(s.lightModelAmbient, at));
                return { code: '\u0007' + r, type: 'gl_LightModelParameters' };
            }
            case 'gl_FrontMaterial':
            case 'gl_BackMaterial': {
                const r = this.stateRegister('material', 5, (s, out, at) => {
                    const m = s.materialFront;
                    out.set(m.emission, at);
                    out.set(m.ambient, at + 4);
                    out.set(m.diffuse, at + 8);
                    out.set(m.specular, at + 12);
                    out.set([m.shininess, 0, 0, 0], at + 16);
                });
                return { code: '\u0008' + r, type: 'gl_MaterialParameters' };
            }
            case 'gl_DepthRange':
                return { code: '\u0009', type: 'gl_DepthRangeParameters' };
        }
        const texcoord = /^gl_MultiTexCoord([0-7])$/.exec(name);
        if (texcoord !== null && vertex) {
            const n = Number(texcoord[1]);
            return { code: n < 3 ? this.input('texcoord' + n, 3 + n, 'u.currentTex[' + n + ']') : 'vec4f(0.0, 0.0, 0.0, 1.0)', type: 'vec4' };
        }
        throw new GlslError('unsupported identifier ' + name + ' in a ' + (this.stage === ShaderStage.Vertex ? 'vertex' : 'fragment') + ' shader');
    }

    expr(e: Expr): Value {
        switch (e.kind) {
            case ExpressionKind.Number:
                return e.float ? { code: literal(Number(e.text)), type: 'float' } : { code: String(Number(e.text)), type: 'int', constant: Number(e.text) };
            case ExpressionKind.Boolean:
                return { code: String(e.value), type: 'bool' };
            case ExpressionKind.Identifier:
                return this.ident(e.name);
            case ExpressionKind.Member:
                return this.member(this.expr(e.object), e.name);
            case ExpressionKind.Index:
                return this.index(this.expr(e.object), this.expr(e.index));
            case ExpressionKind.Unary: {
                const v = this.expr(e.operand);
                if (e.op === '+') {
                    return { code: v.code, type: v.type };
                }
                if (e.op === '!') {
                    return { code: '!' + this.paren(v.code), type: v.type };
                }
                return { code: '-' + this.paren(v.code), type: v.type, constant: v.constant === undefined ? undefined : -v.constant };
            }
            case ExpressionKind.Binary:
                return this.binaryValue(e.op, this.expr(e.left), this.expr(e.right));
            case ExpressionKind.Ternary: {
                const cond = this.convert(this.expr(e.cond), 'bool');
                let a = this.expr(e.a);
                let b = this.expr(e.b);
                const type = a.type === 'int' && b.type === 'float' ? 'float' : a.type;
                a = this.convert(a, type);
                b = this.convert(b, type);
                return { code: 'select(' + b.code + ', ' + a.code + ', ' + cond.code + ')', type };
            }
            case ExpressionKind.Call:
                return this.call(e.name, e.args.map(a => this.expr(a)));
            case ExpressionKind.Assignment:
            case ExpressionKind.Step:
                throw new GlslError('assignments inside expressions are not supported');
        }
    }

    private paren(code: string): string {
        return /^[\w.]+$/.test(code) ? code : '(' + code + ')';
    }

    /** `v` as `type`: ints to floats, scalars to vectors. */
    convert(v: Value, type: string): Value {
        if (v.type === type) {
            return v;
        }
        if (v.type === 'int' && type === 'float') {
            return { code: v.constant !== undefined ? literal(v.constant) : 'f32(' + v.code + ')', type };
        }
        if (v.type === 'float' && type === 'int') {
            return { code: 'i32(' + v.code + ')', type };
        }
        if (size(v.type) === 1 && size(type) > 1) {
            const s = this.convert(v, scalar(type));
            return { code: wgslType(type) + '(' + s.code + ')', type };
        }
        if (size(v.type) === size(type) && size(type) > 1) {
            return { code: wgslType(type) + '(' + v.code + ')', type };
        }
        throw new GlslError('cannot convert ' + v.type + ' to ' + type);
    }

    private binaryValue(op: string, a: Value, b: Value): Value {
        if (op === '&&' || op === '||') {
            return { code: this.paren(a.code) + ' ' + op + ' ' + this.paren(b.code), type: 'bool' };
        }
        if (op === '^^') {
            return { code: this.paren(a.code) + ' != ' + this.paren(b.code), type: 'bool' };
        }
        // Arithmetic between ints and floats promotes the ints (drivers of the day allowed it).
        if (scalar(a.type) === 'int' && scalar(b.type) === 'float' && !isMatrix(a.type)) {
            a = this.convert(a, vector('float', size(a.type)));
        }
        if (scalar(b.type) === 'int' && scalar(a.type) === 'float' && !isMatrix(b.type)) {
            b = this.convert(b, vector('float', size(b.type)));
        }
        const code = this.paren(a.code) + ' ' + op + ' ' + this.paren(b.code);
        if (op === '==' || op === '!=') {
            if (size(a.type) > 1 || isMatrix(a.type)) {
                return { code: (op === '==' ? 'all(' : 'any(') + code + ')', type: 'bool' };
            }
            return { code, type: 'bool' };
        }
        if (op === '<' || op === '>' || op === '<=' || op === '>=') {
            return { code, type: 'bool' };
        }
        let type: string;
        if (isMatrix(a.type) && isMatrix(b.type)) {
            type = a.type;
        } else if (isMatrix(a.type)) {
            type = size(b.type) > 1 && op === '*' ? b.type : a.type;
        } else if (isMatrix(b.type)) {
            type = size(a.type) > 1 && op === '*' ? a.type : b.type;
        } else {
            type = size(a.type) >= size(b.type) ? a.type : b.type;
        }
        const constant = a.constant !== undefined && b.constant !== undefined && type === 'int' ? Math.trunc(op === '+' ? a.constant + b.constant : op === '-' ? a.constant - b.constant : op === '*' ? a.constant * b.constant : a.constant / b.constant) : undefined;
        return { code, type, constant };
    }

    private member(object: Value, name: string): Value {
        const type = object.type;
        if (type.startsWith('struct:')) {
            const field = this.structs.get(type)?.find(f => f.name === name);
            if (field === undefined) {
                throw new GlslError('no field ' + name + ' in ' + type.slice(7));
            }
            return { code: object.code + '.f_' + name, type: field.type, lvalue: object.lvalue };
        }
        if (size(type) > 1 || (size(type) === 1 && /^[xrs]$/.test(name))) {
            // Swizzles, in any of GLSL's three alphabets.
            const map: Record<string, string> = { x: 'x', y: 'y', z: 'z', w: 'w', r: 'x', g: 'y', b: 'z', a: 'w', s: 'x', t: 'y', p: 'z', q: 'w' };
            if (!/^[xyzwrgbastpq]{1,4}$/.test(name)) {
                throw new GlslError('bad swizzle .' + name);
            }
            const swizzle = [...name].map(c => map[c]).join('');
            const repeated = new Set(swizzle).size !== swizzle.length;
            const code = size(type) === 1 ? 'vec4' + (scalar(type) === 'int' ? 'i' : 'f') + '(' + object.code + ')' + '.' + swizzle : object.code + '.' + swizzle;
            return { code, type: vector(scalar(type), name.length), lvalue: object.lvalue === true && !repeated && size(type) > 1 };
        }
        const marker = object.code.charCodeAt(0);
        const r = Number(object.code.slice(1));
        if (type === 'gl_FogParameters' && marker === 6) {
            if (name === 'color') {
                return { code: 'u.regs[' + r + ']', type: 'vec4' };
            }
            const i = ['density', 'start', 'end', 'scale'].indexOf(name);
            if (i >= 0) {
                return { code: 'u.regs[' + (r + 1) + '].' + 'xyzw'[i], type: 'float' };
            }
        }
        if (type === 'gl_LightModelParameters' && marker === 7 && name === 'ambient') {
            return { code: 'u.regs[' + r + ']', type: 'vec4' };
        }
        if (type === 'gl_MaterialParameters' && marker === 8) {
            const i = ['emission', 'ambient', 'diffuse', 'specular'].indexOf(name);
            if (i >= 0) {
                return { code: 'u.regs[' + (r + i) + ']', type: 'vec4' };
            }
            if (name === 'shininess') {
                return { code: 'u.regs[' + (r + 4) + '].x', type: 'float' };
            }
        }
        if (type === 'gl_LightSourceParameters' && marker === 5) {
            const field = LIGHT_FIELDS[name];
            if (field !== undefined) {
                return { code: 'u.regs[' + (r + field[0]) + ']' + field[1], type: LIGHT_TYPES[name] ?? 'vec4' };
            }
        }
        if (type === 'gl_DepthRangeParameters') {
            const component = { near: 'x', far: 'y', diff: 'z' }[name];
            if (component) {
                const reg = this.stateRegister('depthRange', 1, (s, out, at) => {
                    out[at] = s.depthNear;
                    out[at + 1] = s.depthFar;
                    out[at + 2] = s.depthFar - s.depthNear;
                });
                return { code: 'u.regs[' + reg + '].' + component, type: 'float' };
            }
        }
        throw new GlslError('unsupported member .' + name + ' of ' + type);
    }

    private index(object: Value, index: Value): Value {
        const type = object.type;
        const marker = object.code.charCodeAt(0);
        const constant = index.constant;
        if (type === 'vec4[]' && (marker === 2 || marker === 3)) {
            if (constant === undefined || constant < 0 || constant > (marker === 2 ? 7 : 0)) {
                throw new GlslError('gl_TexCoord / gl_FragData need a constant index');
            }
            if (marker === 3) {
                return { code: 'outColor', type: 'vec4', lvalue: true };
            }
            if (this.immediate) {
                if (constant > 1) {
                    throw new GlslError('immediate texture coordinate set beyond 1');
                }
                // The fixed-function vertex supplies s, t and r after its texture matrix.
                return { code: 'vec4f(v.uv' + constant + ', v.uvR.' + 'xy'[constant] + ', 1.0)', type: 'vec4' };
            }
            return this.stage === ShaderStage.Vertex ? { code: 'oT' + constant, type: 'vec4', lvalue: true } : { code: 'v.t' + constant, type: 'vec4' };
        }
        if (type === 'mat4[]' && marker === 4) {
            if (constant === undefined || constant < 0 || constant > 7) {
                throw new GlslError('gl_TextureMatrix needs a constant index');
            }
            const r = this.stateRegister('texmatrix' + constant, 4, (s, out, at) => out.set(s.textureMatrix(Math.min(constant, s.units.length - 1)), at));
            return { code: 'mat4x4f(u.regs[' + r + '], u.regs[' + (r + 1) + '], u.regs[' + (r + 2) + '], u.regs[' + (r + 3) + '])', type: 'mat4' };
        }
        if (type === 'gl_LightSourceParameters[]' && marker === 5) {
            if (constant === undefined || constant < 0 || constant > 7) {
                throw new GlslError('gl_LightSource needs a constant index');
            }
            const r = this.stateRegister('light' + constant, 8, (s, out, at) => packLight(s, constant, out, at));
            return { code: '\u0005' + r, type: 'gl_LightSourceParameters' };
        }
        if (type.endsWith('[]') && marker === 1) {
            const uniform = this.uniforms.get(object.code.slice(1))!;
            const stride = isMatrix(uniform.type) ? Number(uniform.type[3]) : 1;
            const at = constant !== undefined ? String(uniform.register + Math.min(Math.max(constant, 0), uniform.size - 1) * stride) : uniform.register + ' + clamp(' + this.convert(index, 'int').code + ', 0, ' + (uniform.size - 1) + ')' + (stride > 1 ? ' * ' + stride : '');
            return this.uniformValue(uniform, at);
        }
        const i = this.convert(index, 'int').code;
        if (isMatrix(type)) {
            return { code: object.code + '[' + i + ']', type: 'vec' + type[3], lvalue: object.lvalue };
        }
        if (size(type) > 1) {
            return { code: object.code + '[' + i + ']', type: scalar(type), lvalue: object.lvalue };
        }
        throw new GlslError('cannot index ' + type);
    }

    private call(name: string, args: Value[]): Value {
        const n = args.length;
        const helper = this.stageFunctions.get(name);
        if (helper !== undefined) {
            if (n !== helper.parameters.length) throw new GlslError('wrong argument count for ' + name);
            const values = args.map((arg, i) => this.convert(arg, helper.parameters[i].type).code);
            return { code: this.functionName(name) + '(' + values.join(', ') + ')', type: helper.type };
        }
        // Constructors.
        if (TYPES.has(name) && !name.startsWith('sampler') && name !== 'void') {
            return this.construct(name, args);
        }
        const sameType = (indices: number[]): string => {
            const widest = indices.map(i => args[i].type).reduce((w, t) => (size(t) > size(w) ? t : w), 'float');
            const type = vector('float', Math.max(1, size(widest)));
            for (const i of indices) {
                args[i] = this.convert(args[i], type);
            }
            return type;
        };
        const fn = (wgsl: string, type: string) => ({ code: wgsl + '(' + args.map(a => a.code).join(', ') + ')', type });
        switch (name) {
            case 'radians':
            case 'degrees':
            case 'sin':
            case 'cos':
            case 'tan':
            case 'asin':
            case 'acos':
            case 'exp':
            case 'log':
            case 'exp2':
            case 'log2':
            case 'sqrt':
            case 'abs':
            case 'sign':
            case 'floor':
            case 'ceil':
            case 'fract':
            case 'normalize':
                return fn(name, sameType([0]));
            case 'inversesqrt':
                return fn('inverseSqrt', sameType([0]));
            case 'atan':
                if (n === 2) {
                    return fn('atan2', sameType([0, 1]));
                }
                return fn('atan', sameType([0]));
            case 'pow':
                return fn('pow', sameType([0, 1]));
            case 'mod': {
                const type = sameType([0, 1]);
                if (type === 'float') {
                    this.helpers.add('mod');
                    return fn('glslModF', type);
                }
                return { code: '(' + args[0].code + ' - ' + args[1].code + ' * floor(' + args[0].code + ' / ' + args[1].code + '))', type };
            }
            case 'min':
            case 'max':
                return fn(name, sameType([0, 1]));
            case 'clamp':
                return fn('clamp', sameType([0, 1, 2]));
            case 'mix': {
                const type = sameType([0, 1]);
                args[2] = this.convert(args[2], size(args[2].type) === 1 ? 'float' : type);
                return fn('mix', type);
            }
            case 'step':
                return fn('step', sameType([0, 1]));
            case 'smoothstep':
                return fn('smoothstep', sameType([0, 1, 2]));
            case 'length':
                sameType([0]);
                return fn('length', 'float');
            case 'distance':
                sameType([0, 1]);
                return fn('distance', 'float');
            case 'dot':
                sameType([0, 1]);
                return fn('dot', 'float');
            case 'cross':
                return fn('cross', 'vec3');
            case 'reflect':
                return fn('reflect', sameType([0, 1]));
            case 'refract': {
                const type = sameType([0, 1]);
                args[2] = this.convert(args[2], 'float');
                return fn('refract', type);
            }
            case 'faceforward':
                return fn('faceForward', sameType([0, 1, 2]));
            case 'lessThan':
            case 'lessThanEqual':
            case 'greaterThan':
            case 'greaterThanEqual':
            case 'equal':
            case 'notEqual': {
                const op = { lessThan: '<', lessThanEqual: '<=', greaterThan: '>', greaterThanEqual: '>=', equal: '==', notEqual: '!=' }[name];
                return { code: '(' + args[0].code + ' ' + op + ' ' + args[1].code + ')', type: vector('bool', size(args[0].type)) };
            }
            case 'any':
            case 'all':
                return fn(name, 'bool');
            case 'not':
                return { code: '!' + this.paren(args[0].code), type: args[0].type };
            case 'texture1D':
            case 'texture2D':
            case 'texture2DRect':
            case 'texture3D':
            case 'textureCube':
            case 'texture2DProj':
            case 'texture3DProj':
            case 'texture2DLod':
            case 'texture3DLod':
            case 'textureCubeLod':
                return this.texture(name, args);
            case 'ftransform':
                return { code: '(u.projection * (t.modelview * ' + this.builtin('gl_Vertex').code + '))', type: 'vec4' };
        }
        throw new GlslError('unsupported function ' + name);
    }

    private construct(type: string, args: Value[]): Value {
        if (isMatrix(type)) {
            const n = Number(type[3]);
            if (args.length === 1 && size(args[0].type) === 1) {
                // A diagonal matrix.
                const d = this.convert(args[0], 'float').code;
                const columns = Array.from({ length: n }, (_, c) => 'vec' + n + 'f(' + Array.from({ length: n }, (_, r) => (r === c ? d : '0.0')).join(', ') + ')');
                return { code: wgslType(type) + '(' + columns.join(', ') + ')', type };
            }
            if (args.length === 1 && isMatrix(args[0].type)) {
                const m = Number(args[0].type[3]);
                if (m === n) {
                    return args[0];
                }
                if (m > n) {
                    return { code: wgslType(type) + '(' + Array.from({ length: n }, (_, c) => args[0].code + '[' + c + '].' + 'xyzw'.slice(0, n)).join(', ') + ')', type };
                }
                throw new GlslError('cannot widen a matrix');
            }
            return { code: wgslType(type) + '(' + args.map(a => this.convert(a, size(a.type) === 1 ? 'float' : a.type).code).join(', ') + ')', type };
        }
        const n = size(type);
        const s = scalar(type);
        if (n === 1) {
            const a = args[0];
            const first = size(a.type) > 1 ? { code: a.code + '.x', type: scalar(a.type) } : a;
            if (s === 'float') {
                return { code: scalar(first.type) === 'float' ? first.code : 'f32(' + first.code + ')', type };
            }
            if (s === 'int') {
                return { code: 'i32(' + first.code + ')', type, constant: first.constant };
            }
            return { code: 'bool(' + first.code + ')', type };
        }
        if (args.length === 1 && size(args[0].type) > n) {
            return { code: wgslType(type) + '(' + args[0].code + '.' + 'xyzw'.slice(0, n) + ')', type };
        }
        const parts = args.map(a => {
            const k = size(a.type);
            if (k === 0) {
                throw new GlslError('cannot build ' + type + ' from ' + a.type);
            }
            return scalar(a.type) === s ? a.code : wgslType(vector(s, k)) + '(' + a.code + ')';
        });
        return { code: wgslType(type) + '(' + parts.join(', ') + ')', type };
    }

    private texture(name: string, args: Value[]): Value {
        const sampler = args[0].sampler;
        if (sampler === undefined) {
            throw new GlslError(name + ' needs a sampler uniform');
        }
        if (this.stage === ShaderStage.Fragment && this.controlDepth > 0 && !name.endsWith('Lod')) {
            throw new GlslError(name + ' under control flow is not supported');
        }
        const uniform = this.uniforms.get(sampler)!;
        const texture = '\u000eT' + sampler + '\u000f';
        const samplerName = '\u000eS' + sampler + '\u000f';
        let coord = args[1].code;
        const type = args[1].type;
        if (name.endsWith('Proj')) {
            const n = size(type);
            const dims = name === 'texture2DProj' ? 2 : 3;
            coord = '(' + coord + '.' + 'xyz'.slice(0, dims) + ' / ' + coord + '.' + 'xyzw'[n - 1] + ')';
        } else if (name === 'texture1D') {
            coord = 'vec2f(' + coord + ', 0.5)';
        } else if (uniform.type === 'sampler2DRect') {
            // Rectangle textures are 2D textures here: texel coordinates become normalized ones.
            coord = '(' + coord + ' / vec2f(textureDimensions(' + texture + ')))';
        }
        let call: string;
        if (name.endsWith('Lod')) {
            call = 'textureSampleLevel(' + texture + ', ' + samplerName + ', ' + coord + ', ' + this.convert(args[2], 'float').code + ')';
        } else if (this.stage === ShaderStage.Vertex) {
            call = 'textureSampleLevel(' + texture + ', ' + samplerName + ', ' + coord + ', 0.0)';
        } else if (args.length > 2) {
            call = 'textureSampleBias(' + texture + ', ' + samplerName + ', ' + coord + ', ' + this.convert(args[2], 'float').code + ')';
        } else {
            call = 'textureSample(' + texture + ', ' + samplerName + ', ' + coord + ')';
        }
        return { code: this.immediate ? call : '\u000eC' + sampler + '\u000f(' + call + ')', type: 'vec4' };
    }
}

function literal(x: number): string {
    if (!Number.isFinite(x)) return x > 0 ? '0x1.fffffep+127f' : '-0x1.fffffep+127f';
    const s = String(Math.fround(x));
    return /[.e]/.test(s) ? s : s + '.0';
}

/** A vertex and fragment shader linked: its uniforms, and its WGSL for any assignment of sampler units. */
export class GlslLinked {
    readonly immediate: boolean;
    readonly uniformRegisterCount: number;
    readonly uniforms: GlslUniform[] = [];
    private readonly locations: GlslUniform[] = [];
    private readonly activeSamplers: Set<string>;
    private readonly vertexBody: string;
    private readonly fragmentBody: string | null;
    private readonly globalsCode: string;
    private readonly varyingList: { name: string; type: string }[];
    private readonly inputList: ProgramInput[];
    private readonly normalMatrix: boolean;
    private readonly packState: ((s: GlState, out: Float32Array) => void) | undefined;
    private readonly id = nextId++;

    readonly attributeLocations = new Map<string, number>();
    private readonly attributeSlots = new Map<number, number>();

    // OpenGL 2.1 LinkProgram assigns consecutive generic indices to each active matrix attribute.
    constructor(vertex: GlslShader | null, fragment: GlslShader | null, bindings: ReadonlyMap<string, number> = new Map()) {
        this.immediate = vertex === null;
        const attributeTypes = new Map(vertex?.globals.filter(g => g.qualifier === StorageQualifier.Attribute).map(g => [g.name, g.type]));
        const uniformMap = new Map<string, GlslUniform>();
        const varyings = new Map<string, string>();
        const constants = new Map<string, string>();
        let register = 0;
        const constantDecls: Global[] = [];
        const privates = new Map<ShaderStage, Map<string, string>>();
        const structs = new Map<string, readonly { name: string; type: string }[]>();
        let moduleScope = '';
        for (const shader of [vertex, fragment]) {
            if (shader === null) {
                continue;
            }
            for (const [type, fields] of shader.structs) {
                structs.set(type, fields);
                moduleScope += 'struct ' + wgslType(type) + ' {\n' + fields.map(f => '    f_' + f.name + ': ' + wgslType(f.type) + ',\n').join('') + '}\n';
            }
            const stagePrivates = new Map<string, string>();
            privates.set(shader.stage, stagePrivates);
            for (const g of shader.globals) {
                if (g.qualifier === StorageQualifier.Global) {
                    stagePrivates.set(g.name, g.type);
                    moduleScope += 'var<private> gp' + (shader.stage === ShaderStage.Vertex ? 'v' : 'f') + '_' + g.name + ': ' + wgslType(g.type) + ';\n';
                    continue;
                }
                if (g.qualifier === StorageQualifier.Uniform) {
                    const existing = uniformMap.get(g.name);
                    if (existing !== undefined) {
                        if (existing.type !== g.type) {
                            throw new GlslError('uniform ' + g.name + ' declared as ' + existing.type + ' and ' + g.type);
                        }
                        continue;
                    }
                    const count = SAMPLER_DIMENSION[g.type] !== undefined && !this.immediate ? 0 : (isMatrix(g.type) ? Number(g.type[3]) : 1) * (g.size ?? 1);
                    if (g.type === 'sampler1D') {
                        throw new GlslError('sampler1D is not supported');
                    }
                    const uniform = { name: g.name, type: g.type, kind: uniformKind(g.type), size: g.size ?? 1, array: g.size !== undefined, register };
                    register += count;
                    uniformMap.set(g.name, uniform);
                    this.uniforms.push(uniform);
                    const stride = count / uniform.size;
                    for (let i = 0; i < uniform.size; i++) {
                        this.locations.push({ ...uniform, register: uniform.register + i * stride, size: uniform.size - i });
                    }
                } else if (g.qualifier === StorageQualifier.Varying) {
                    if (this.immediate) {
                        throw new GlslError('no vertex shader supplies varying ' + g.name);
                    }
                    if (size(g.type) === 0 || scalar(g.type) !== 'float' || g.size !== undefined) {
                        throw new GlslError('varying ' + g.name + ' of type ' + g.type);
                    }
                    const existing = varyings.get(g.name);
                    if (existing !== undefined && existing !== g.type) {
                        throw new GlslError('varying ' + g.name + ' declared as ' + existing + ' and ' + g.type);
                    }
                    varyings.set(g.name, g.type);
                } else if (g.qualifier === StorageQualifier.Const) {
                    if (!constants.has(g.name)) {
                        constants.set(g.name, g.type);
                        constantDecls.push(g);
                    }
                }
            }
        }
        if (register > PROGRAM_REGISTERS) {
            throw new GlslError('too many uniforms');
        }
        if (varyings.size > 5) {
            throw new GlslError('more than 5 varyings');
        }
        this.uniformRegisterCount = register;
        const generator = new Generator(uniformMap, attributeTypes, varyings, constants, register, privates, structs, this.immediate);
        let globals = moduleScope;
        for (const c of constantDecls) {
            if (c.init === undefined || c.size !== undefined) {
                throw new GlslError('const ' + c.name);
            }
            globals += 'const g_' + c.name + ': ' + wgslType(c.type) + ' = ' + generator.convert(generator.expr(c.init), c.type).code + ';\n';
        }
        this.vertexBody = vertex === null ? '' : generator.generate(vertex);
        this.fragmentBody = fragment === null ? null : generator.generate(fragment);
        this.globalsCode = globals + generator.helperCode();
        // OpenGL 2.1 active uniforms: only samplers referenced by the linked code occupy texture units.
        const linkedCode = this.vertexBody + (this.fragmentBody ?? '') + this.globalsCode;
        this.activeSamplers = new Set(Array.from(linkedCode.matchAll(/\u000eT(\w+)\u000f/g), match => match[1]));
        this.varyingList = [...varyings].map(([name, type]) => ({ name, type: wgslType(type) }));
        const inputs = generator.inputs;
        const active = [...attributeTypes].filter(([name]) => inputs.has('attr_' + name + '_0'));
        const occupied = new Set<number>();
        const physical = new Set([...inputs.values()].map(input => input.slot));
        // Reserve explicit bindings first, then find a free run for each unbound attribute.
        for (const [name, type] of active.sort(([a], [b]) => Number(bindings.has(b)) - Number(bindings.has(a)))) {
            const width = isMatrix(type) ? Number(type[3]) : 1;
            let location = bindings.get(name) ?? 0;
            if (!bindings.has(name)) {
                while (Array.from({ length: width }, (_, i) => occupied.has(location + i)).some(Boolean)) {
                    location++;
                }
            }
            if (location + width > 16) {
                throw new GlslError('too many vertex attributes');
            }
            this.attributeLocations.set(name, location);
            for (let i = 0; i < width; i++) {
                occupied.add(location + i);
                let slot = 0;
                while (physical.has(slot)) {
                    slot++;
                }
                if (slot >= 16) {
                    throw new GlslError('too many vertex inputs');
                }
                physical.add(slot);
                this.attributeSlots.set(slot, location + i);
                const key = 'attr_' + name + '_' + i;
                inputs.set(key, { ...inputs.get(key)!, slot });
            }
        }
        this.inputList = [...inputs.values()];
        this.normalMatrix = generator.normalMatrix;
        this.packState = generator.packFunction();
    }

    // OpenGL 2.1 glGetUniformLocation, including a named array element.
    uniformLocation(name: string): number {
        const match = /^(\w+)(?:\[(\d+)\])?$/.exec(name);
        if (!match) {
            return -1;
        }
        const first = this.locations.findIndex(u => u.name === match[1] && (SAMPLER_DIMENSION[u.type] === undefined || this.activeSamplers.has(u.name)));
        const index = Number(match[2] ?? 0);
        return first >= 0 && (!match[2] || this.locations[first].array) && index < this.locations[first].size ? first + index : -1;
    }

    /** The uniform at a location, or undefined. */
    uniform(location: number): GlslUniform | undefined {
        return this.locations[location];
    }

    /**
     * The program for the sampler units the program's sampler uniforms hold, over `registers`
     * (user uniforms first, then GL state from where `pack` writes it).
     */
    program(units: ReadonlyMap<string, number>, registers: Float32Array): TranslatedProgram | null {
        const samplers = new Map<number, SamplerDimension>();
        let key = 'glsl' + this.id;
        const resolve = (code: string) =>
            code.replace(/\u000e([TSC])(\w+)\u000f/g, (_all, kind: string, name: string) => {
                const unit = units.get(name) ?? 0;
                return (kind === 'T' ? 'texture' : kind === 'S' ? 'sampler' : 'sampleColor') + unit;
            });
        for (const u of this.uniforms) {
            const dimension = SAMPLER_DIMENSION[u.type];
            if (dimension === undefined || !this.activeSamplers.has(u.name)) {
                continue;
            }
            const unit = units.get(u.name) ?? 0;
            const existing = samplers.get(unit);
            // OpenGL 2.1 DrawArrays/DrawElements: active samplers of different types on one unit invalidate the draw.
            if (existing !== undefined && existing !== dimension) {
                return null;
            }
            samplers.set(unit, dimension);
            key += ',' + u.name + '=' + unit;
        }
        const pack = this.packState;
        return {
            key,
            globals: resolve(this.globalsCode),
            vertex: { inputs: this.inputList, attributes: this.attributeSlots, body: resolve(this.vertexBody), direct3D: false },
            fragment: this.fragmentBody === null ? null : { body: resolve(this.fragmentBody), samplers, fixedFog: false },
            varyings: this.varyingList,
            registers,
            normalMatrix: this.normalMatrix,
            pack: pack === undefined ? undefined : s => pack(s, registers),
        };
    }
}

let nextId = 1;
