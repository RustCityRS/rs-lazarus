import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const repo = resolve(import.meta.dir, '../../..');

test('emitted iterators preserve their element type, independent traversal and JVM casts', async () => {
    const work = mkdtempSync(join(tmpdir(), 'lazarus-iterator-'));
    const jdk = (tool: string) => process.env.JAVA_HOME ? join(process.env.JAVA_HOME, 'bin', tool) : tool;
    try {
        const classes = join(work, 'classes');
        const project = join(work, 'project');
        const jar = join(work, 'probe.jar');
        const mapping = join(work, 'mapping.tsv');
        mkdirSync(classes);
        execFileSync(jdk('javac'), [
            '-source', '8', '-target', '8', '-d', classes, join(import.meta.dir, 'fixtures/iterators/Probe.java'),
            join(import.meta.dir, 'fixtures/iterators/Rows.java'),
        ]);
        const members = readdirSync(classes).filter(file => file.endsWith('.class') && file !== 'Oracle.class');
        execFileSync(jdk('jar'), ['cf', jar, ...members], { cwd: classes });
        writeFileSync(mapping, [
            'kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment',
            ...members.map(file => {
                const name = file.slice(0, -'.class'.length);
                return ['class', name, '', '', '', '', name, ''].join('\t');
            }),
            'field\tSignatureUse\trows\tLjava/lang/Iterable;\t\t\trows\t',
            'field\tSkill\tlevel\tI\t\t\tlevel\t',
            'field\tHolder\tcurrent\tLjava/util/Iterator;\t\t\tcurrent\t',
            'field\tRows\tmatches\tLjava/util/Iterator;\t\t\tmatches\t',
        ].join('\n'));
        execFileSync('cargo', [
            'run', '--quiet', '-p', 'lazarus-cli', '--', 'decompile', jar,
            '--out', project, '--mapping', mapping, '--no-unscatter',
        ], { cwd: repo });

        const src = join(project, 'src');
        const { AliasedRows, MixedCursor, PageHolder, Probe, Rows } = await import(pathToFileURL(join(src, 'index.ts')).href);
        const oracle = execFileSync(jdk('java'), ['-cp', classes, 'Oracle'], { encoding: 'utf8' });
        const waiting = Probe.waiting().iterator();
        const next = waiting.next();
        expect(next).toBeInstanceOf(Promise);
        expect([
            ...Probe.observe(), (await next).level, await Probe.pollute(), await Rows.firstMatch(), await AliasedRows.polluted(),
            await PageHolder.unchecked(new MixedCursor(['foreign'])),
        ]).toEqual(oracle.trim().split(/\r?\n/).map(Number));

        for (const [name, contract] of [
            ['SkillRows', 'Iterable<Skill>'],
            ['SkillCursor', 'Iterator<Skill>'],
            ['PageCursor', 'Iterator<Page>'],
            ['ArrayRows', 'Iterable<Skill>'],
        ]) {
            expect(readFileSync(join(src, name + '.ts'), 'utf8')).toContain('implements ' + contract);
        }
        writeFileSync(join(src, 'consumer.ts'), [
            "import { Holder, MixedCursor, SignatureUse, SingleCursor, type AliasedRows, type ArrayRows, type InheritedSkillRows,",
            "    type Page, type PageCursor, type PageSource, type Pages, type Rows, type Skill, type SkillCursor, type SkillRows,",
            "    type Source, type WaitingRows } from './index';",
            "import type { Iterable } from './std/java/lang/Iterable';",
            "import type { Iterator } from './std/java/util/Iterator';",
            "import type { ListIterator } from './std/java/util/ListIterator';",
            "import type { Integer } from './std/java/lang/Integer';",
            'declare const rows: Rows, unsafeRows: AliasedRows;',
            'const row: Integer | null = await rows.matches!.next();',
            '// @ts-expect-error A raw alias writes a string into the stored list.',
            'const leaked: Integer | null = await unsafeRows.iterator()!.next();',
            'declare const skills: SkillRows, inherited: InheritedSkillRows, cursor: SkillCursor, another: ArrayRows;',
            'declare const pages: Pages, direct: PageCursor, mixed: MixedCursor;',
            'declare const source: Source<Page>, derived: PageSource, bidirectional: ListIterator<Page>;',
            'declare const inputs: Array<Skill | null>;',
            'declare const waiting: WaitingRows;',
            'const ready: Skill | null = skills.iterator()!.next();',
            'const delayed: Skill | null = await waiting.iterator()!.next();',
            'const arraySkill: Skill | null = new MixedCursor(inputs).next();',
            'const onePage: Page | null = new SingleCursor(pages.iterator()!.next()).next();',
            'const same: Iterable<Skill> = another;',
            'const skillSource: Iterable<Skill> = skills;',
            'const skillIterator: Iterator<Skill> = inherited.iterator()!;',
            'const skill: Skill | null = cursor.next();',
            'const page: Page | null = pages.iterator()!.next();',
            'const pageIterator: Iterator<Page> = direct;',
            'const genericPage: Page | null = source.iterator()!.next();',
            'const inheritedPage: Page | null = derived.iterator()!.next();',
            'const previous: Page | null = SignatureUse.samePages(bidirectional)!.previous();',
            'const holder = new Holder(direct);',
            'const stored: Page | null = await holder.current!.next();',
            'const held: Page | null = await holder.iterator()!.next();',
            'holder.replace(pages);',
            'holder.rewind(bidirectional);',
            '// @ts-expect-error This holder was constructed with a page cursor.',
            'holder.replace(skills);',
            '// @ts-expect-error A page holder cannot store a skill cursor.',
            'holder.current = cursor;',
            'const fields: Iterable<Skill> = new SignatureUse(skills).rows!;',
            '// @ts-expect-error This constructor specifically takes an iterable of skills.',
            'new SignatureUse(pages);',
            '// @ts-expect-error A heterogeneous raw cursor can also return a string.',
            'const allSkills: Skill | null = mixed.next();',
        ].join('\n'));
        const modules = join(repo, 'std/node_modules');
        symlinkSync(modules, join(project, 'node_modules'), 'junction');
        execFileSync(process.execPath, [join(modules, 'typescript/bin/tsc'), '--project', project], { stdio: 'inherit' });
    } finally {
        rmSync(work, { recursive: true, force: true });
    }
}, 120_000);
