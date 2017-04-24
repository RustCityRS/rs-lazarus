// Copied by rs-lazarus from its std/tools/bundle.ts into the Old School RuneScape (rev 140) client
// (built 2017-04-24), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

import fs from 'node:fs';
import { basename, dirname, resolve } from 'node:path';
import { deflateRawSync } from 'node:zlib';
import { minify } from 'terser';
import { clientPropertyMangling } from './bundleProperties';
import { nth_identifier } from './identifier.js';

// `--entry <file>`: another entry module than src/boot.ts (the WasmGC build's src/wasm-boot.ts),
// bundled the same way, its client members not mangled (the glue names them).
// `--out <name>`: dist/<name> in place of dist/client.js, without the page that loads client.js.
const args = process.argv.slice(2);
const option = (name: string): string | undefined => {
    const i = args.indexOf(name);
    if (i < 0) return undefined;
    const value = args[i + 1];
    args.splice(i, 2);
    return value;
};
const entryArg = option('--entry');
const outName = option('--out') ?? 'client.js';
const clientDirArg = args[0];
if (!clientDirArg) {
    console.error('Usage: bun std/tools/bundle.ts <clientDir> [dev] [--entry <file> --out <name>]');
    process.exit(1);
}

const clientDir = resolve(clientDirArg);
const production = args[1] !== 'dev';
const bootPath = resolve(clientDir, 'src', 'boot.ts');
const entrypoint = entryArg ? resolve(clientDir, entryArg) : bootPath;
const mainEntry = entrypoint === bootPath;
if (!fs.existsSync(entrypoint)) {
    console.error(`Missing client entrypoint: ${entrypoint}`);
    process.exit(1);
}

// The client's WASM files (wasm/: its natives, the JS5 decompressors), baked into client.js
// deflated and in base64 (runtime jvm/wasmAsset.ts inflates them), so a server needs only the page
// and client.js. Deflated they take two fifths of the space plain base64 does. A TypeScript build
// leaves out the client itself (client.wasm), left there by a WasmGC build.
const wasmDir = resolve(clientDir, 'wasm');
const bakedWasm: Record<string, string> = {};
if (fs.existsSync(wasmDir)) {
    for (const name of fs.readdirSync(wasmDir).sort()) {
        if (!name.endsWith('.wasm') || (mainEntry && name === 'client.wasm')) continue;
        bakedWasm[name] = deflateRawSync(fs.readFileSync(resolve(wasmDir, name)), { level: 9 }).toString('base64');
    }
}

// Classpath resources (`resource/`: loading-bar GIFs/PNGs, extracted from the JAR or copied from
// the client's `resource/` directory), packed into `client.js` as base64 so `getResourceAsStream`
// resolves synchronously in `dist/`.
const resourceDir = resolve(clientDir, 'resource');
const bakedResources: Record<string, string> = {};
if (fs.existsSync(resourceDir)) {
    const walkResources = (dir: string, prefix: string): void => {
        for (const entry of fs.readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
            const rel = `${prefix}${entry.name}`;
            const full = resolve(dir, entry.name);
            if (entry.isDirectory()) {
                walkResources(full, `${rel}/`);
            } else if (entry.isFile()) {
                bakedResources[rel] = fs.readFileSync(full).toString('base64');
            }
        }
    };
    walkResources(resourceDir, '');
}

const enum WorkerBackend {
    OpenGL,
    DirectX,
}

type WorkerEntry = { module: string; start: string; backend?: WorkerBackend };

/**
 * Bakes a vendored runtime worker into client.js so the deployed applet needs no additional script URL.
 * The worker is an ES module, so it must be started with `new Worker(url, { type: 'module' })`.
 */
async function buildWorker(entries: WorkerEntry[]): Promise<string | undefined> {
    if (!entries.length) return undefined;
    const first = entries[0];
    const entry = resolve(clientDir, 'src', '.' + first.start + '.' + process.pid + '.ts');
    const code = entries.map(({ module, start }) => `import { ${start} } from './${module}';`);
    if (first.backend !== undefined) {
        code.push("import { RenderBackend, listenForRenderer } from './std/gpu/worker/connection';");
        const backends = entries.map(({ backend, start }) => `[RenderBackend.${backend === WorkerBackend.OpenGL ? 'OpenGL' : 'DirectX'}]: ${start}`).join(', ');
        code.push(`listenForRenderer({ ${backends} });`);
    } else {
        code.push(`${first.start}();`);
    }
    fs.writeFileSync(entry, code.join('\n') + '\n');
    try {
        const workerBuild = await Bun.build({
            entrypoints: [entry],
            target: 'browser',
            minify: production,
            drop: production ? ['console.log', 'console.debug', 'console.info'] : [],
        });
        if (!workerBuild.success) {
            throw new Error(workerBuild.logs.map(String).join('\n'));
        }
        return (await workerBuild.outputs[0].text()).replace(/\r?\n?\/\/# sourceMappingURL=[^\r\n]*\s*$/, '\n');
    } finally {
        fs.rmSync(entry, { force: true });
    }
}

// The generated boot entry preloads the graphics libraries used by this applet.
const boot = fs.readFileSync(bootPath, 'utf8');
const hasGl = boot.includes('initJoglWebGpu') || boot.includes('JagglLibrary');
const hasDx = boot.includes('JagdxLibrary');
const dx: WorkerEntry = { module: 'std/gpu/dx/render-worker', start: 'runRenderWorker', backend: WorkerBackend.DirectX };
const gl: WorkerEntry = { module: 'std/gpu/gl/render-worker', start: 'runGlWorker', backend: WorkerBackend.OpenGL };
const disk: WorkerEntry = { module: 'std/web/disk-worker', start: 'runDiskWorker' };
const bakeGl = hasGl && fs.existsSync(resolve(clientDir, 'src', gl.module + '.ts'));
const bakeDx = hasDx && fs.existsSync(resolve(clientDir, 'src', dx.module + '.ts'));
const [diskWorker, renderWorker] = await Promise.all([
    fs.existsSync(resolve(clientDir, 'src', disk.module + '.ts')) ? buildWorker([disk]) : undefined,
    buildWorker([...(bakeGl ? [gl] : []), ...(bakeDx ? [dx] : [])]),
]);

const build = await Bun.build({
    entrypoints: [entrypoint],
    target: 'browser',
    // Used in memory only to discover the exact set of bundled TS files for property mangling;
    // no `.map` file is emitted to disk.
    sourcemap: 'external',
    minify: production,
    drop: production ? ['console.log', 'console.debug', 'console.info'] : [],
    define: {
        LAZARUS_WASM: JSON.stringify(bakedWasm),
        LAZARUS_RESOURCES: JSON.stringify(bakedResources),
        ...(diskWorker !== undefined ? { LAZARUS_DISK_WORKER: JSON.stringify(diskWorker) } : {}),
        LAZARUS_RENDER_WORKER: renderWorker === undefined ? 'undefined' : JSON.stringify(renderWorker),
        LAZARUS_RENDER_APIS: String(Number(bakeGl) | Number(bakeDx) << 1),
    },
});

if (!build.success) {
    for (const log of build.logs) console.error(log);
    process.exit(1);
}

const bundle = build.outputs[0];
let source = await bundle.text();
// Strip the trailing `//# sourceMappingURL=...` comment since we do not emit `.map` files.
source = source.replace(/\r?\n?\/\/# sourceMappingURL=[^\r\n]*\s*$/, '\n');

if (production) {
    const mapText = (await bundle.sourcemap?.text()) ?? '';
    const mapSources: string[] = mapText ? (JSON.parse(mapText).sources ?? []) : [];
    const entryDir = dirname(entrypoint);
    const resolvedSources = mapSources.map((s) => resolve(entryDir, s));
    // A discarded getstatic can still initialize its Java class through a property getter.
    // Bun removes the initialization runtime when the client has no lazy classes.
    const hasClassInitializers = !mapSources.length || mapSources.some(path =>
        basename(path) === 'class-initialization.ts' && basename(dirname(path)) === 'jvm'
    );

    const compressed = await minify(source, {
        format: { ascii_only: true },
        toplevel: true,
        compress: { ecma: 2020, pure_getters: hasClassInitializers ? false : 'strict' },
        mangle: {
            nth_identifier,
            properties: mainEntry ? clientPropertyMangling(clientDir, 'src/boot.ts', resolvedSources) : false,
        },
    });
    if (!compressed.code) {
        throw new Error('Terser did not emit minified client code');
    }
    source = compressed.code;
}

const distDir = resolve(clientDir, 'dist');
fs.mkdirSync(distDir, { recursive: true });
// Clean up legacy boot.js / source map artifacts if present.
for (const stale of ['boot.js', 'boot.js.map', 'client.js.map']) {
    fs.rmSync(resolve(distDir, stale), { force: true });
}
// The notice the decompiler put at the top of the client's files (that they are generated, and
// where to change them), from boot.ts's leading comment.
const notice: string[] = [];
for (const line of fs.readFileSync(bootPath, 'utf8').split(/\r?\n/)) {
    if (!line.startsWith('//')) break;
    notice.push(line.replace(/^\/\/ ?/, '').replaceAll('*/', '* /'));
}
let banner = notice.length > 0 ? `/* ${notice.join('\n   ')} */\n` : '';
// Keep the project's license notices in standalone bundles after minification.
const licensePath = resolve(clientDir, 'LICENSE.md');
if (fs.existsSync(licensePath)) {
    const license = fs.readFileSync(licensePath, 'utf8').trimEnd().replaceAll('*/', '* /');
    banner += `/*!\n${license}\n*/\n`;
}
fs.writeFileSync(resolve(distDir, outName), banner + source);
if (outName !== 'client.js') {
    console.log(`[lazarus-bundle] Built ${resolve(distDir, outName)} (${(source.length / 1024).toFixed(1)} KB, ${production ? 'minified' : 'dev'})`);
    process.exit(0);
}
// The server serves the generated applet configuration (and any local splash image it names)
// next to the page.
const configPath = resolve(clientDir, 'jav_config.ws');
if (fs.existsSync(configPath)) {
    fs.copyFileSync(configPath, resolve(distDir, 'jav_config.ws'));
    const configText = fs.readFileSync(configPath, 'utf8');
    let splashName: string | null = null;
    for (const line of configText.split(/\r?\n/)) {
        const m = /^param=image=(.+)$/.exec(line);
        if (m) {
            const candidate = m[1].trim();
            if (candidate && candidate !== '.' && candidate !== '..' && !/[\\/:]/.test(candidate)) {
                splashName = candidate;
            }
        }
    }
    if (splashName !== null) {
        const splashSrc = resolve(clientDir, splashName);
        if (fs.existsSync(splashSrc)) {
            fs.copyFileSync(splashSrc, resolve(distDir, splashName));
        }
    }
}
// from older builds: a separate page script (its code is now inline in client.html), and the
// page under its old name
fs.rmSync(resolve(distDir, 'page.js'), { force: true });
fs.rmSync(resolve(distDir, 'index.html'), { force: true });

// The page's code (`src/page.ts`): starts the client (`client.js`) in a worker and hosts it. It
// goes inline in the page's one module script, so `client.js` is the only script file. Nothing in
// it is mangled, since it only speaks to the worker through plain message objects.
const pageEntry = resolve(clientDir, 'src', 'page.ts');
async function buildPage(clientPath: string, wasm: Record<string, string>): Promise<string> {
    const pageBuild = await Bun.build({
        entrypoints: [pageEntry],
        target: 'browser',
        minify: production,
        drop: production ? ['console.log', 'console.debug', 'console.info'] : [],
        define: { LAZARUS_CLIENT: JSON.stringify(clientPath), LAZARUS_WASM: JSON.stringify(wasm) },
    });
    if (!pageBuild.success) {
        for (const log of pageBuild.logs) console.error(log);
        process.exit(1);
    }
    return pageBuild.outputs[0].text();
}

async function pageCode(clientPath: string): Promise<string> {
    // The page bakes in only the WASM it loads itself (an old client's MIDI synth, played on the page).
    let code = await buildPage(clientPath, {});
    const pageWasm = Object.fromEntries(Object.entries(bakedWasm).filter(([name]) => code.includes(`/wasm/${name}`)));
    if (Object.keys(pageWasm).length > 0) code = await buildPage(clientPath, pageWasm);
    code = code.replace(/\r?\n?\/\/# sourceMappingURL=[^\r\n]*\s*$/, '\n');
    if (production) {
        const compressed = await minify(code, { format: { ascii_only: true }, toplevel: true, compress: { ecma: 2020 } });
        if (!compressed.code) throw new Error('Terser did not emit minified page code');
        code = compressed.code;
    }
    // Inside a <script> element, `</script` would end it.
    return code.trim().replace(/<\/(script)/gi, '<\\/$1');
}

/** `html` with the page's code in its module script (the one `<script type="module">`), the client at `clientPath`. */
async function withPageCode(html: string, clientPath: string): Promise<string> {
    const script = /<script type="module"( src="[^"]*")?>[\s\S]*?<\/script>/;
    if (!script.test(html)) throw new Error('client.html has no <script type="module"> for the page code');
    const code = await pageCode(clientPath);
    return html.replace(script, () => `<script type="module">${code}</script>`);
}

// The page at the client's root (`client.html`, client at `dist/client.js`) and a copy next to
// `dist/client.js` to deploy on its own.
const rootHtmlPath = resolve(clientDir, 'client.html');
if (fs.existsSync(rootHtmlPath)) {
    const rootHtml = fs.readFileSync(rootHtmlPath, 'utf8');
    if (fs.existsSync(pageEntry)) {
        fs.writeFileSync(rootHtmlPath, await withPageCode(rootHtml, 'dist/client.js'));
        fs.writeFileSync(resolve(distDir, 'client.html'), await withPageCode(rootHtml, 'client.js'));
    } else {
        // the client on the page's main thread: the page loads `client.js` itself, named exactly so
        // (a host such as rs-majula's rewrites `"client.js"` to where it serves the script)
        fs.writeFileSync(resolve(distDir, 'client.html'), rootHtml.replace('"./dist/client.js"', '"client.js"'));
    }
}

console.log(
    `[lazarus-bundle] Built ${resolve(distDir, 'client.js')} (${(source.length / 1024).toFixed(1)} KB, ${production ? 'minified' : 'dev'})`,
);
