import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const repo = resolve(import.meta.dir, '../../..');

interface Probe {
    read(pause: boolean): number | Promise<number>;
    read$steps(pause: boolean): number;
    overridden(pause: boolean): Promise<number>;
    throughInterface(pause: boolean): Promise<number>;
}

interface ProbeClass {
    make(): Probe;
    callInherited(receiver: Probe, pause: boolean): number | Promise<number>;
}

test('independent instance methods suspend only when needed and preserve their receiver', async () => {
    const work = mkdtempSync(join(tmpdir(), 'lazarus-maybe-async-'));
    const jdk = (tool: string) => process.env.JAVA_HOME ? join(process.env.JAVA_HOME, 'bin', tool) : tool;
    try {
        const classes = join(work, 'classes');
        const project = join(work, 'project');
        const jar = join(work, 'probe.jar');
        const mapping = join(work, 'mapping.tsv');
        mkdirSync(classes);
        execFileSync(jdk('javac'), ['-source', '8', '-target', '8', '-d', classes, join(import.meta.dir, 'fixtures/maybe-async/Probe.java')]);
        execFileSync(jdk('jar'), ['cf', jar, '-C', classes, '.']);
        const rows = [
            ['Probe', 'read', '(Z)I'],
            ['Probe', 'callInherited', '(LChild;Z)I'],
            ['Probe', 'throughInterface', '(Z)I'],
            ['Probe', 'overridden', '(Z)I'],
            ['Child', 'overridden', '(Z)I'],
        ];
        writeFileSync(mapping, [
            'kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment',
            ...rows.map(row => ['maybe_async', ...row, '', '', '', ''].join('\t')),
        ].join('\n'));
        execFileSync('cargo', ['run', '--quiet', '-p', 'lazarus-cli', '--', 'decompile', jar, '-o', project, '-m', mapping], { cwd: repo });
        const classesModule = await import(pathToFileURL(join(project, 'src/index.ts')).href);
        const probeClass = Object.values(classesModule).find(owner => typeof owner === 'function' && Object.hasOwn(owner, 'make')) as ProbeClass;
        const probe = probeClass.make();
        expect(probeClass.callInherited(probe, false)).toBe(8);
        expect(probe.read$steps(false)).toBe(99);
        const cloned = Object.assign(Object.create(Object.getPrototypeOf(probe)), probe);
        expect(cloned.read(false)).toBe(10);
        const pending = probeClass.callInherited(probe, true);
        expect(pending).toBeInstanceOf(Promise);
        expect(await pending).toBe(10);
        const viaInterface = probe.throughInterface(false);
        expect(viaInterface).toBeInstanceOf(Promise);
        expect(await viaInterface).toBe(12);
        const viaOverride = probe.overridden(false);
        expect(viaOverride).toBeInstanceOf(Promise);
        expect(await viaOverride).toBe(15);
    } finally {
        rmSync(work, { recursive: true, force: true });
    }
}, 120_000);
