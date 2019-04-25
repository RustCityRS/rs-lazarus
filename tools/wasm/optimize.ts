// Copied by rs-lazarus from its std/tools/wasm/optimize.ts into the Old School RuneScape (rev 180)
// client (built 2019-04-25), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The WasmGC build's optimizer: optimizes lazarus-wasm's module with Binaryen's wasm-opt.
//
//   bun std/tools/wasm/optimize.ts <in.wasm> [out.wasm] [--names]   (out defaults to in, replaced)
//
// --names keeps the function names (profiles and stack traces read them; they are a sixth of the
// module), for dev builds. LAZARUS_WASM_OPT selects a native wasm-opt instead of the npm build.
//
// Closed world: the glue only hands back references the module gave it, so wasm-opt may refine,
// merge and finalize the client's types and devirtualize calls (GUFA). Never
// `--traps-never-happen` or `--ignore-implicit-traps`: the raw build relies on its traps (array
// bounds, null, divide, cast), which the try trampolines turn into Java exceptions.

import { spawnSync } from 'node:child_process';
import { closeSync, openSync, renameSync, rmSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';

const args: string[] = process.argv.slice(2);
const names = args.includes('--names');
const [input, output = input] = args.filter((a) => a !== '--names');
if (!input) {
    console.error('usage: bun optimize.ts <in.wasm> [out.wasm] [--names]');
    process.exit(2);
}
const native = process.env.LAZARUS_WASM_OPT;
const command = native || process.execPath;
const prefix = native ? [] : [join(dirname(createRequire(import.meta.url).resolve('binaryen/package.json')), 'bin', 'wasm-opt')];

// only what the module uses and browsers ship (-all would turn on proposals such as custom
// descriptors, whose exact types Chrome rejects)
const features = [
    '--enable-gc',
    '--enable-reference-types',
    '--enable-exception-handling',
    '--enable-multivalue',
    '--enable-nontrapping-float-to-int',
    '--enable-sign-ext',
    '--enable-bulk-memory',
    '--enable-mutable-globals',
    '--disable-multimemory',
];
const passes = [
    ...features,
    '--closed-world',
    ...(names ? ['-g'] : []),
    '--type-ssa',
    '-O3',
    '--gufa',
    '-O3',
    '--type-merging',
    '--type-finalizing',
    '-O3',
];
const before = statSync(input).size;
const t0 = performance.now();
// Only native Windows wasm-opt needs a file because its stdout translates LF to CRLF.
// Keep stdout for the npm build, whose virtual filesystem cannot open files under Bun on Windows.
const tmp = `${output}.${process.pid}.tmp`;
const fd = native && process.platform === 'win32' ? undefined : openSync(tmp, 'wx');
try {
    try {
        const r = fd === undefined
            ? spawnSync(command, [input, ...passes, '-o', tmp], { stdio: 'inherit' })
            : spawnSync(command, [...prefix, input, ...passes, '-o', '-'], { stdio: ['ignore', fd, 'inherit'] });
        if (r.error) throw r.error;
        if (r.status !== 0) throw new Error(`wasm-opt failed (${r.status ?? r.signal})`);
    } finally {
        if (fd !== undefined) closeSync(fd);
    }
    renameSync(tmp, output);
} catch (error) {
    rmSync(tmp, { force: true });
    throw error;
}
const after = statSync(output).size;
console.error(`wasm-opt: ${before} -> ${after} bytes in ${((performance.now() - t0) / 1000).toFixed(1)} s`);
