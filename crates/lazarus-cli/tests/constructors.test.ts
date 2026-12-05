import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const repo = resolve(import.meta.dir, '../../..');

test('a parameterized constructor can initialize an abstract base through super', async () => {
    const work = mkdtempSync(join(tmpdir(), 'lazarus-constructors-'));
    const jdk = (tool: string) => process.env.JAVA_HOME ? join(process.env.JAVA_HOME, 'bin', tool) : tool;
    try {
        const classes = join(work, 'classes');
        const jar = join(work, 'probe.jar');
        const project = join(work, 'project');
        const mapping = join(work, 'mapping.tsv');
        mkdirSync(classes);
        execFileSync(jdk('javac'), [
            '-source', '8', '-target', '8', '-d', classes, join(import.meta.dir, 'fixtures/constructors/Probe.java'),
        ]);
        const members = readdirSync(classes).filter(file => file.endsWith('.class') && file !== 'Oracle.class');
        execFileSync(jdk('jar'), ['cf', jar, ...members], { cwd: classes });
        const names = members.map(file => file.slice(0, -'.class'.length));
        writeFileSync(mapping, [
            'kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment',
            ...names.map(name => ['class', name, '', '', '', '', name, ''].join('\t')),
            'field\tEvent\teventType\tI\t\t\teventType\t',
            'field\tEvent\tnativeValue\tI\t\t\tnativeValue\t',
            'field\tReport\tpayload\tI\t\t\tpayload\t',
        ].join('\n'));
        execFileSync('cargo', [
            'run', '--quiet', '-p', 'lazarus-cli', '--', 'decompile', jar,
            '--out', project, '--mapping', mapping, '--no-unscatter',
        ], { cwd: repo });

        const src = join(project, 'src');
        const { EmptyEvent, Probe, Report } = await import(pathToFileURL(join(src, 'index.ts')).href);
        // The base calls an override before assigning observedType. The override reads
        // Java's zero default and writes a subclass field that must survive construction.
        for (const input of [0, 37, -9]) {
            const oracle = execFileSync(jdk('java'), ['-cp', classes, 'Oracle', String(input)], { encoding: 'utf8' });
            expect(Array.from(Probe.events(input))).toEqual(oracle.trim().split(/\r?\n/).map(Number));
        }
        const generated = (name: string) => readFileSync(join(src, name + '.ts'), 'utf8');
        const event = generated('Event');
        expect(generated('$jni')).toContain('nativeValue:I');
        await import(pathToFileURL(join(src, '$jni.ts')).href);
        const { jniSetField } = await import(pathToFileURL(join(src, 'std/jvm/jni.ts')).href);
        const report = new Report(2, 3);
        expect(report.nativeValue).toBe(0);
        jniSetField(report, 'eventType:I', 19);
        expect(Probe.eventTypeOf(report)).toBe(19);
        expect(Probe.empty()).toBeInstanceOf(EmptyEvent);
        expect(event).toMatch(/^\s*(?:public )?nativeValue: number = 0;/m);
        expect(generated('Report')).toMatch(/^\s*(?:public )?payload: number\b/m);
        expect(event).toMatch(/\bprotected constructor\(\w+: number\)/);
        expect(event).toContain('readonly eventType: number;');
        expect(generated('EmptyBase')).toMatch(/\bprotected constructor\(\)/);
        const callers = generated('Probe');
        expect(callers).toMatch(/checkCast\([^,]+, Event\)/);
        for (const child of ['Report', 'Reply']) {
            const subclass = generated(child);
            expect(subclass).toMatch(/^\s*(?:public )?constructor\(/m);
            expect(subclass).toMatch(/^\s*super\(\w+\);/m);
            expect(callers).toContain('new ' + child + '(');
        }
        writeFileSync(join(src, 'consumer.ts'), [
            "import { EmptyEvent, Probe, Reply, Report } from './index';",
            'new EmptyEvent();',
            'Probe.eventTypeOf(new Reply(1));',
            'const report = new Report(1, 2);',
            'report.payload = 7;',
            'report.nativeValue = 6;',
            '// @ts-expect-error Client TypeScript can only assign eventType during construction.',
            'report.eventType = 5;',
        ].join('\n'));
        const modules = join(repo, 'std/node_modules');
        symlinkSync(modules, join(project, 'node_modules'), 'junction');
        execFileSync(process.execPath, [join(modules, 'typescript/bin/tsc'), '--project', project]);
    } finally {
        rmSync(work, { recursive: true, force: true });
    }
}, 120_000);
