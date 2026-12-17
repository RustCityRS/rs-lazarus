// Rebuilds lazarus-wasm.wasm (the compiler a decompiled client ships in tools/wasm/) from
// rs-lazarus's crates/lazarus-wasm. Run after changing that crate; not copied into clients.
//
//   bun std/tools/wasm/build-compiler.ts
//
// Needs Rust's wasm32-unknown-unknown target (`rustup target add wasm32-unknown-unknown`).

import { spawnSync } from 'node:child_process';
import { copyFileSync, statSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const workspace = join(here, '../../..');
const target = resolve(workspace, process.env.CARGO_TARGET_DIR ?? 'target');
// deep IR (long expression chains) recurses deeply: a 64 MiB stack in linear memory
const rustflags = ['-C', 'link-arg=-zstack-size=67108864', '-C', 'strip=debuginfo'].join(' ');
const r = spawnSync(
    'cargo',
    [
        'rustc', '-p', 'lazarus-wasm', '--locked', '--release', '--lib',
        '--target', 'wasm32-unknown-unknown', '--crate-type', 'cdylib', '--target-dir', target,
    ],
    { cwd: workspace, stdio: 'inherit', env: { ...process.env, RUSTFLAGS: rustflags } },
);
if (r.status !== 0) {
    console.error(`cargo failed (${r.status ?? r.signal})`);
    process.exit(1);
}
const built = join(target, 'wasm32-unknown-unknown/release/lazarus_wasm.wasm');
const out = join(here, 'lazarus-wasm.wasm');
copyFileSync(built, out);
console.error(`${out}: ${statSync(out).size} bytes`);
