// Publishes decompiled clients. Each client in `.github/clients.json` is downloaded from the
// OpenRS2 archive, decompiled with lazarus and pushed to its own branch, `client/<name>`, as a
// single commit dated when the client was built. The commit holds the output's `dist/` (the
// bundled page, which needs nothing else), what building it again takes (`src/`, `wasm/`, the
// bundler in `tools/`, `client.html`, `jav_config.ws`, `tsconfig.json`, `package.json` and `bun.lock`) and its
// README.
//
//   bun .github/scripts/clients.ts fetch       download the clients into .openrs2/ (files already there are kept)
//   bun .github/scripts/clients.ts decompile   decompile them into out/<name> and type-check the output
//   bun .github/scripts/clients.ts publish     replace each client/<name> branch with one new commit
//
// A `clients.json` entry:
//   name       the branch is `client/<name>`; also the revision label passed to lazarus
//   client     the client's artifact id in the OpenRS2 archive (https://archive.openrs2.org/clients/<id>)
//   overlay    optional artifact id of a loader whose classes replace stubs in the client (530 HD)
//   mapping    optional mapping file, relative to the repository root
//   soundfont  optional .sf2 baked into the client's MIDI synth (225, 289), relative to the
//              repository root; encoding it takes ffmpeg
//
// Environment: LAZARUS (the lazarus binary, default target/release/lazarus), ZIG (read by
// lazarus), OPENRS2_CACHE (default .openrs2), OUT (default out), REMOTE (default origin).

import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, resolve } from 'node:path';
import { gunzipSync } from 'node:zlib';

interface Client {
    name: string;
    client: number;
    overlay?: number;
    mapping?: string;
    soundfont?: string;
}

/** What the OpenRS2 archive says about an artifact. */
interface Artifact {
    id: number;
    build: string;
    /** `YYYY-MM-DD HH:MM:SS`, as the archive shows it */
    timestamp: string;
    type: string;
    format: string;
    sha1: string;
}

const ARCHIVE = 'https://archive.openrs2.org/clients';
/** What of a client's output goes on its branch. */
const PUBLISHED = ['README.md', 'src', 'dist', 'wasm', 'tools', 'client.html', 'jav_config.ws', 'tsconfig.json', 'package.json', 'bun.lock'];
const root = resolve(import.meta.dir, '../..');
const clients: Client[] = JSON.parse(readFileSync(join(root, '.github/clients.json'), 'utf8'));
const cache = resolve(root, process.env.OPENRS2_CACHE ?? '.openrs2');
const outRoot = resolve(root, process.env.OUT ?? 'out');

const jarPath = (id: number) => join(cache, `${id}.jar`);
const metaPath = (id: number) => join(cache, `${id}.json`);
const readMeta = (id: number): Artifact => JSON.parse(readFileSync(metaPath(id), 'utf8'));

async function get(url: string): Promise<Response> {
    let last: unknown;
    for (let attempt = 0; attempt < 3; attempt++) {
        if (attempt > 0) await Bun.sleep(5000 * attempt);
        try {
            const res = await fetch(url);
            if (res.ok) return res;
            last = new Error(`${url}: HTTP ${res.status}`);
            if (res.status < 500) break;
        } catch (e) {
            last = e;
        }
    }
    throw last;
}

/** A value from the table at the top of an artifact's page. */
function field(page: string, name: string): string {
    const m = page.match(new RegExp(`<th[^>]*>\\s*${name}\\s*</th>\\s*<td[^>]*>([\\s\\S]*?)</td>`));
    if (!m) throw new Error(`no ${name} on the OpenRS2 page`);
    return m[1].replace(/<[^>]+>/g, '').trim();
}

/** The Pack200 stream in an artifact of the `pack200` format. */
function pack200(data: Buffer): Buffer {
    if (data.readUInt32BE(0) === 0xcafed00d) return data;
    // Jagex's loaders kept it gzipped but without gzip's two magic bytes
    const gz = data[0] === 0x1f && data[1] === 0x8b ? data : Buffer.concat([Buffer.from([0x1f, 0x8b]), data]);
    return gunzipSync(gz);
}

async function fetchArtifact(id: number): Promise<void> {
    if (existsSync(jarPath(id)) && existsSync(metaPath(id))) {
        console.log(`${id}: cached`);
        return;
    }
    const page = await (await get(`${ARCHIVE}/${id}`)).text();
    const meta: Artifact = {
        id,
        build: field(page, 'Build'),
        timestamp: field(page, 'Timestamp'),
        type: field(page, 'Type'),
        format: field(page, 'Format'),
        sha1: field(page, 'SHA-1').toLowerCase(),
    };
    const data = Buffer.from(await (await get(`${ARCHIVE}/${id}.dat`)).arrayBuffer());
    const sha1 = createHash('sha1').update(data).digest('hex');
    if (sha1 !== meta.sha1) throw new Error(`${id}: downloaded SHA-1 ${sha1}, OpenRS2 says ${meta.sha1}`);
    mkdirSync(cache, { recursive: true });
    if (meta.format === 'jar') {
        writeFileSync(jarPath(id), data);
    } else if (meta.format === 'pack200') {
        const pack = join(cache, `${id}.pack`);
        writeFileSync(pack, pack200(data));
        execFileSync('unpack200', [pack, jarPath(id)], { stdio: 'inherit' });
        rmSync(pack);
    } else {
        throw new Error(`${id}: can't read the ${meta.format} format`);
    }
    // written last, so an interrupted download is fetched again
    writeFileSync(metaPath(id), JSON.stringify(meta, null, 4) + '\n');
    console.log(`${id}: build ${meta.build} ${meta.type} (${meta.format}), built ${meta.timestamp}`);
}

function run(cmd: string, args: string[], cwd = root): void {
    const r = spawnSync(cmd, args, { cwd, stdio: 'inherit' });
    if (r.status !== 0) throw new Error(`${cmd} ${args.join(' ')} failed: ${r.error ?? r.signal ?? `exit ${r.status}`}`);
}

function decompile(): void {
    const exe = process.platform === 'win32' ? 'lazarus.exe' : 'lazarus';
    const lazarus = process.env.LAZARUS ?? join(root, 'target/release', exe);
    const tsc = join(root, 'std/node_modules/typescript/bin/tsc');
    for (const c of clients) {
        const out = join(outRoot, c.name);
        const args = ['decompile', jarPath(c.client), '-o', out, '--rev', c.name];
        args.push('--std-path', relative(out, join(root, 'std')));
        if (c.overlay !== undefined) args.push('--overlay', jarPath(c.overlay));
        if (c.mapping) args.push('-m', join(root, c.mapping));
        if (c.soundfont) args.push('--soundfont', join(root, c.soundfont));
        // the build date the generated files' notice states
        args.push('--built', readMeta(c.client).timestamp.slice(0, 10));
        run(lazarus, args);
        // the output's own packages (e.g. @webgpu/types), which its type-check needs
        run('bun', ['install'], out);
        run('node', [tsc, '--noEmit', '-p', out]);
    }
}

function git(args: string[], opts: { cwd?: string; env?: NodeJS.ProcessEnv } = {}): string {
    return execFileSync('git', args, {
        cwd: opts.cwd ?? root,
        env: opts.env ?? process.env,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'inherit'],
    }).trim();
}

function publish(): void {
    const remote = process.env.REMOTE ?? 'origin';
    const gitDir = git(['rev-parse', '--absolute-git-dir']);
    const version = process.env.GITHUB_REF_NAME ?? git(['describe', '--tags', '--always']);
    const head = git(['rev-parse', '--short=12', 'HEAD']);
    for (const c of clients) {
        const out = join(outRoot, c.name);
        const date = readMeta(c.client).timestamp.replace(' ', 'T') + 'Z';
        const index = join(tmpdir(), `lazarus-${c.name}-${process.pid}.index`);
        rmSync(index, { force: true });
        const env = {
            ...process.env,
            GIT_INDEX_FILE: index,
            GIT_AUTHOR_NAME: 'github-actions[bot]',
            GIT_AUTHOR_EMAIL: '41898282+github-actions[bot]@users.noreply.github.com',
            GIT_COMMITTER_NAME: 'github-actions[bot]',
            GIT_COMMITTER_EMAIL: '41898282+github-actions[bot]@users.noreply.github.com',
            GIT_AUTHOR_DATE: date,
            GIT_COMMITTER_DATE: date,
        };
        // the output directory is the work tree of a commit with no parent
        git(['--git-dir', gitDir, '--work-tree', '.', 'add', '--all', '--force', '--', ...PUBLISHED], { cwd: out, env });
        const tree = git(['--git-dir', gitDir, 'write-tree'], { env });
        rmSync(index, { force: true });
        const message = [
            `RuneScape ${c.name}`,
            '',
            `This commit is dated when the client was built (${readMeta(c.client).timestamp} UTC), not when it was decompiled.`,
            '',
            `Decompiled by rs-lazarus ${version} (${head}) from the OpenRS2 archive:`,
            '',
            ...[c.client, c.overlay]
                .filter((id) => id !== undefined)
                .map((id) => {
                    const a = readMeta(id);
                    return `- ${a.type} (${a.format}), built ${a.timestamp}: ${ARCHIVE}/${id}, SHA-1 ${a.sha1}`;
                }),
        ].join('\n');
        const commit = git(['--git-dir', gitDir, 'commit-tree', tree, '-m', message], { env });
        git(['push', '--force', remote, `${commit}:refs/heads/client/${c.name}`]);
        console.log(`client/${c.name}: ${commit}, dated ${date}`);
    }
}

switch (process.argv[2]) {
    case 'fetch':
        for (const c of clients) {
            await fetchArtifact(c.client);
            if (c.overlay !== undefined) await fetchArtifact(c.overlay);
        }
        break;
    case 'decompile':
        decompile();
        break;
    case 'publish':
        publish();
        break;
    default:
        console.error('usage: bun .github/scripts/clients.ts fetch|decompile|publish');
        process.exit(2);
}
