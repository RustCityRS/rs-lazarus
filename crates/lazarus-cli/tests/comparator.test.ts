import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const repo = resolve(import.meta.dir, '../../..');

test('Comparator operands are typed while raw calls retain JVM bridge behavior', async () => {
    const work = mkdtempSync(join(tmpdir(), 'lazarus-comparator-'));
    const jdk = (tool: string) => process.env.JAVA_HOME ? join(process.env.JAVA_HOME, 'bin', tool) : tool;
    try {
        const classes = join(work, 'classes');
        const project = join(work, 'project');
        const jar = join(work, 'probe.jar');
        const mapping = join(work, 'mapping.tsv');
        mkdirSync(classes);
        execFileSync(jdk('javac'), [
            '-source', '8', '-target', '8', '-d', classes, join(import.meta.dir, 'fixtures/comparator/Probe.java'),
        ]);
        const members = readdirSync(classes).filter(file => file.endsWith('.class') && file !== 'Oracle.class');
        execFileSync(jdk('jar'), ['cf', jar, ...members], { cwd: classes });
        writeFileSync(mapping, [
            'kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment',
            ...members.map(file => {
                const name = file.slice(0, -'.class'.length);
                return ['class', name, '', '', '', '', name, ''].join('\t');
            }),
            'field\tProbe\torder\tLjava/util/Comparator;\t\t\torder\t',
        ].join('\n'));
        execFileSync('cargo', [
            'run', '--quiet', '-p', 'lazarus-cli', '--', 'decompile', jar,
            '--out', project, '--mapping', mapping, '--no-unscatter',
        ], { cwd: repo });

        const src = join(project, 'src');
        const { Probe, Rank } = await import(pathToFileURL(join(src, 'index.ts')).href);
        const oracle = execFileSync(jdk('java'), ['-cp', classes, 'Oracle'], { encoding: 'utf8' });
        const expected = oracle.trim().split(/\r?\n/).map(line => line.split(',').map(Number));
        for (const [mode, values] of expected.entries()) {
            const probe = new Probe(mode === 3 || mode === 6 ? null : Probe.rankOrder());
            expect([
                ...Probe.observe(mode), ...Probe.natural(mode),
                ...probe.rawView(mode, false), ...probe.rawView(mode, true),
            ]).toEqual(values);
        }
        // A failing JVM receiver check happens before the argument expression can run.
        expect(Array.from(Probe.natural(3))).toEqual([-10, 1]);
        expect(new Probe(Probe.rankOrder()).ordered(new Rank(8), new Rank(3))).toBe(5);

        for (const direction of [1, -1]) {
            const sorted = execFileSync(jdk('java'), ['-cp', classes, 'Oracle', String(direction)], { encoding: 'utf8' });
            expect(Array.from(Probe.sorted(direction))).toEqual(sorted.trim().split(/\r?\n/).map(Number));
        }
        const { ClassCastException } = await import(pathToFileURL(join(src, 'std/java/lang/ClassCastException.ts')).href);
        expect(() => new Probe(Probe.rankOrder()).sortRaw([new Rank(1), {}])).toThrow(ClassCastException);
        // JS callers can put a foreign object in a Rank[] without a JVM array-store check.
        expect(() => Probe.sortRanks([new Rank(1), {}], 1)).toThrow(ClassCastException);
        const callers = readFileSync(join(src, 'Probe.ts'), 'utf8');
        expect(callers).toMatch(/static sortRanks\([^}]*Arrays\.sortBy\(/);
        expect(callers).toMatch(/\bsortRaw\([^}]*Arrays\.sort\(/);
        for (const name of ['RankOrder', 'ErasedRankOrder']) {
            const comparator = readFileSync(join(src, name + '.ts'), 'utf8');
            expect(comparator).toContain('implements Comparator<Rank>');
        }
        writeFileSync(join(src, 'consumer.ts'), [
            "import { InheritedRankOrder, Probe, Rank, RawOrder } from './index';",
            "import type { Comparator } from './std/java/util/Comparator';",
            'const comparator: Comparator<Rank> = Probe.rankOrder()!;',
            'const probe = new Probe(comparator);',
            'const rank = new Rank(1);',
            'probe.order!.compare(rank, null);',
            '// @ts-expect-error The result of rankOrder compares ranks.',
            'Probe.rankOrder()!.compare(rank, "wrong");',
            '// @ts-expect-error The field compares ranks.',
            'probe.order!.compare("wrong", rank);',
            'new InheritedRankOrder().compare(rank, rank);',
            '// @ts-expect-error The concrete bridge narrows both operands of the inherited raw comparator.',
            'new InheritedRankOrder().compare("wrong", rank);',
            'new RawOrder().compare("first", "second");',
        ].join('\n'));
        const modules = join(repo, 'std/node_modules');
        symlinkSync(modules, join(project, 'node_modules'), 'junction');
        execFileSync(process.execPath, [join(modules, 'typescript/bin/tsc'), '--project', project]);
    } finally {
        rmSync(work, { recursive: true, force: true });
    }
}, 120_000);
