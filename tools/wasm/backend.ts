// Copied by rs-lazarus from its std/tools/wasm/backend.ts into the Old School RuneScape (rev 145)
// client (built 2017-06-13), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The WasmGC build's compiler: lazarus IR (frontend.ts) to a WasmGC module and its meta JSON.
//
//   bun tools/wasm/backend.ts <ir.json> -o <out.wasm> [--checks trap|explicit]
//
// Runs lazarus-wasm.wasm beside this file: rs-lazarus's crates/lazarus-wasm built for wasm32
// (std/tools/wasm/build-compiler.ts), so a decompiled client compiles its own TypeScript without
// Rust. Writes <out.wasm> and <out.wasm>.json, as the native `lazarus-wasm` command does (set
// LAZARUS_WASM to that command's path to use it instead).

import { spawnSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const args: string[] = process.argv.slice(2);
const at = args.indexOf('-o');
const output = at >= 0 ? args[at + 1] : undefined;
const checks = args.includes('--checks') ? args[args.indexOf('--checks') + 1] : 'trap';
const input = args.find((a, i) => !a.startsWith('-') && args[i - 1] !== '-o' && args[i - 1] !== '--checks');
if (!input || !output || (checks !== 'trap' && checks !== 'explicit')) {
    console.error('usage: bun backend.ts <ir.json> -o <out.wasm> [--checks trap|explicit]');
    process.exit(2);
}

const native = process.env.LAZARUS_WASM;
if (native) {
    const r = spawnSync(native, [input, '-o', output, '--all', '--checks', checks], { stdio: 'inherit' });
    process.exit(r.status ?? 1);
}

const here = dirname(fileURLToPath(import.meta.url));
const module = new WebAssembly.Module(readFileSync(join(here, 'lazarus-wasm.wasm')));
// The compiler calls nothing outside itself; its dependencies still declare a few host imports
// (jar reading's random source), stubbed so a call would say which.
const imports: Record<string, Record<string, () => never>> = {};
for (const imp of WebAssembly.Module.imports(module)) {
    if (imp.kind !== 'function') continue;
    (imports[imp.module] ??= {})[imp.name] = () => {
        throw new Error(`lazarus-wasm called its host: ${imp.module}.${imp.name}`);
    };
}
const instance = new WebAssembly.Instance(module, imports);
const lw = instance.exports as {
    memory: WebAssembly.Memory;
    lw_alloc(n: number): number;
    lw_compile(ptr: number, len: number, flags: number): number;
    lw_out_ptr(which: number): number;
    lw_out_len(which: number): number;
};
const out = (which: number): Uint8Array => new Uint8Array(lw.memory.buffer, lw.lw_out_ptr(which), lw.lw_out_len(which)).slice();
const text = (which: number): string => new TextDecoder().decode(out(which));

const ir = readFileSync(input);
const ptr = lw.lw_alloc(ir.length);
new Uint8Array(lw.memory.buffer, ptr, ir.length).set(ir);
let failed = 0;
try {
    failed = lw.lw_compile(ptr, ir.length, checks === 'explicit' ? 1 : 0);
} catch (e) {
    // a panic aborts (unreachable): its message was kept
    console.error(`lazarus-wasm failed: ${text(3) || e}`);
    process.exit(1);
}
const log = text(2);
if (log) console.error(log);
writeFileSync(`${output}.json`, out(1));
writeFileSync(output, out(0));
if (failed) {
    console.error(`invalid module (written anyway to ${output}): ${text(3)}`);
    process.exit(1);
}
console.error(`wrote ${output}`);
