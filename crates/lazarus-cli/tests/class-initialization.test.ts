import { expect, test } from 'bun:test';
import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';

const repo = resolve(import.meta.dir, '../../..');
const fixture = join(import.meta.dir, 'fixtures/class-initialization');

function jdk(tool: string): string {
    return process.env.JAVA_HOME ? join(process.env.JAVA_HOME, 'bin', tool) : tool;
}

test('emitted Java initializers run once, on first active use, in either entry order', () => {
    const work = mkdtempSync(join(tmpdir(), 'lazarus-clinit-'));
    try {
        const classes = join(work, 'classes');
        const jar = join(work, 'probe.jar');
        const project = join(work, 'project');
        const entry = join(project, 'src/index.ts');
        mkdirSync(classes);
        execFileSync(jdk('javac'), ['-source', '8', '-target', '8', '-d', classes, join(fixture, 'Probe.java')]);
        const members = readdirSync(classes).filter(file => file !== 'Oracle.class');
        execFileSync(jdk('jar'), ['cf', jar, ...members], { cwd: classes });
        execFileSync('cargo', ['run', '--quiet', '-p', 'lazarus-cli', '--', 'decompile', jar, '-o', project, '-m', join(fixture, 'mapping.tsv')], { cwd: repo });

        // Compile the probe with the production pipeline so unused reads are tested after minification.
        writeFileSync(join(project, 'src/boot.ts'), [
            "import { Probe } from './index';",
            "declare const process: { argv: string[]; stdout: { write(text: string): void } };",
            "const read = process.argv[3] === 'true';",
            "const methods = {",
            "    'observeDiscardedField': Probe.observeDiscardedField,",
            "    'observeUnusedConstructorArgument': Probe.observeUnusedConstructorArgument,",
            "    'observeUnusedMethodArgument': Probe.observeUnusedMethodArgument,",
            "};",
            "const result = methods[process.argv[2] as keyof typeof methods](read);",
            "process.stdout.write(result.join('\\n'));",
        ].join('\n'));
        execFileSync(process.execPath, [join(repo, 'std/tools/bundle.ts'), project], { cwd: repo });

        // A new process gives each entry order its own JVM and JavaScript class state.
        const results = [];
        const expected = [];
        const methods = [
            'observeMutual', 'observeIndependent', 'observeSnapshot', 'observeRelocatedTable', 'observeMovedInitializer',
            'observeStaticAssignment', 'observeStaticCall', 'observeNew', 'observePassiveLiteral', 'observeChildField',
            'observeDefaultInterfaces', 'observeDiscardedField', 'observeUnusedConstructorArgument', 'observeUnusedMethodArgument',
        ];
        for (const method of methods) {
            for (const first of ['true', 'false']) {
                const args = [method, first];
                const oracle = execFileSync(jdk('java'), ['-cp', classes, 'Oracle', ...args], { encoding: 'utf8' });
                const actual = execFileSync(process.execPath, [join(fixture, 'observe.ts'), entry, ...args], { encoding: 'utf8' });
                if (['observeDiscardedField', 'observeUnusedConstructorArgument', 'observeUnusedMethodArgument'].includes(method)) {
                    const minified = execFileSync(process.execPath, [join(project, 'dist/client.js'), ...args], { encoding: 'utf8' });
                    expect(minified.trim()).toBe(oracle.trim());
                }
                expected.push({ method, first, values: oracle.trim().split(/\r?\n/).map(Number) });
                results.push({ method, first, values: actual.trim().split(/\r?\n/).map(Number) });
            }
        }
        expect(results).toEqual(expected);
    } finally {
        rmSync(work, { recursive: true, force: true });
    }
}, 120_000);
