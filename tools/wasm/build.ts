// Copied by rs-lazarus from its std/tools/wasm/build.ts into the Old School RuneScape (rev 148)
// client (built 2017-06-29), decompiled to TypeScript on 2026-12-17. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// Builds the WasmGC client from the project's TypeScript: dist/, with the module (wasm/client.wasm)
// baked into client.js.
//
//   bun tools/wasm/build.ts <project dir> [dev] [--no-opt] [--out <name.js>]
//
//   1. frontend.ts   the TypeScript (with Java's primitive types) to lazarus IR
//   2. backend.ts    the IR to a WasmGC module (lazarus-wasm.wasm; LAZARUS_WASM: a native one)
//   3. optimize.ts   Binaryen's wasm-opt (--no-opt: skipped)
//   4. glue.ts       src/wasm-{rt,mirrors,boot}.ts: the runtime as the module's imports
//   5. bundle.ts     dist/client.js, with wasm/client.wasm baked in, and the page that loads it
//                    (--out: dist/<name.js> alone)
//
// dev: an unminified bundle that keeps names (function names in the module, full import names
// for ?wasmdebug's logs). The IR and the unoptimized module go to a temporary directory.

import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const args: string[] = process.argv.slice(2);
const dev = args.includes('dev');
const noOpt = args.includes('--no-opt');
const outAt = args.indexOf('--out');
const outName = outAt >= 0 ? args[outAt + 1] : 'client.js';
const projectArg = args.find((a, i) => !a.startsWith('-') && a !== 'dev' && args[i - 1] !== '--out');
if (!projectArg) {
    console.error('usage: bun tools/wasm/build.ts <project dir> [dev] [--no-opt] [--out <name.js>]');
    process.exit(2);
}
const project = resolve(projectArg);
const here = dirname(fileURLToPath(import.meta.url));
const bun = process.execPath;
const names = dev ? ['--names'] : [];

function step(label: string, script: string, stepArgs: string[]): void {
    const t0 = performance.now();
    const r = spawnSync(bun, [script, ...stepArgs], { stdio: 'inherit' });
    if (r.status !== 0) {
        throw r.error ?? new Error(`wasm build: ${label} failed (${r.status ?? r.signal})`);
    }
    console.error(`wasm build: ${label} done in ${((performance.now() - t0) / 1000).toFixed(1)} s`);
}

const work = mkdtempSync(join(tmpdir(), 'lazarus-wasm-'));
try {
    const ir = join(work, 'client-ir.json');
    const raw = join(work, 'client.noopt.wasm');
    const module = join(project, 'wasm', 'client.wasm');
    mkdirSync(dirname(module), { recursive: true });
    step('front end', join(here, 'frontend.ts'), [project, ir]);
    step('compile', join(here, 'backend.ts'), [ir, '-o', raw]);
    if (noOpt) copyFileSync(raw, module);
    else step('optimize', join(here, 'optimize.ts'), [raw, module, ...names]);
    step('glue', join(here, 'glue.ts'), [project, ir, `${raw}.json`, ...names]);
    const entry = existsSync(join(project, 'src', 'wasm-entry.ts')) ? 'src/wasm-entry.ts' : 'src/wasm-boot.ts';
    step('bundle', join(here, '..', 'bundle.ts'), [project, ...(dev ? ['dev'] : []), '--entry', entry, '--out', outName]);
} finally {
    rmSync(work, { recursive: true, force: true });
}
