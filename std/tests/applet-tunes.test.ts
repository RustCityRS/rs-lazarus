import { afterEach, expect, test } from 'bun:test';
import { AppletTuneBridge } from '../src';
import { AudioCommand, type SignlinkAudioCommand } from '../src/web/page-link';

// browsers have DecompressionStream; this Bun may not
if (typeof DecompressionStream === 'undefined') {
    class Gunzip extends TransformStream<Uint8Array, Uint8Array> {
        constructor(_format: string) {
            const chunks: Uint8Array[] = [];
            super({
                transform: (chunk) => void chunks.push(chunk),
                flush: (out) => out.enqueue(Bun.gunzipSync(Buffer.concat(chunks))),
            });
        }
    }
    globalThis.DecompressionStream = Gunzip as unknown as typeof DecompressionStream;
}

const realFetch = globalThis.fetch;
afterEach(() => {
    globalThis.fetch = realFetch;
});

const midi = (tag: number) => new Uint8Array([0x4d, 0x54, 0x68, 0x64, tag]);
const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

/** A beta applet's page calls, answering each queued name once and `none` after, as gettune() does. */
function applet() {
    const tunes: string[] = [];
    const jingles: string[] = [];
    return {
        tunes,
        jingles,
        jingleLength: 120,
        getTune: () => tunes.shift() ?? 'none',
        getJingle: () => jingles.shift() ?? 'none',
        getCodeBase: () => 'http://world1.example:43595/',
    };
}

function serve(files: Record<string, Uint8Array>, gzip = true): string[] {
    const asked: string[] = [];
    globalThis.fetch = (async (input: string | URL | Request) => {
        const url = String(input);
        asked.push(url);
        const name = url.slice(url.lastIndexOf('/') + 1);
        const body = files[name];
        if (body === undefined) return new Response(null, { status: 404 });
        return new Response(gzip ? Bun.gzipSync(body) : body);
    }) as typeof fetch;
    return asked;
}

function start(page: ReturnType<typeof applet>) {
    const sent: SignlinkAudioCommand[] = [];
    const bridge = new AppletTuneBridge(
        { ...page, getJingleLength: () => page.jingleLength },
        undefined,
        (cmd) => sent.push(cmd),
    );
    bridge.start();
    const played = () => sent.flatMap((c) => (c.kind === AudioCommand.Midi ? [c.bytes[4]] : c.kind === AudioCommand.MidiStop ? ['stop'] : []));
    return { bridge, played };
}

test('fetches the tune from the code base, unzips and plays it', async () => {
    const asked = serve({ 'scape_main.mid.gz': midi(1) });
    const page = applet();
    const { bridge, played } = start(page);
    page.tunes.push('scape_main.mid.gz');
    await sleep(150);
    expect(asked).toEqual(['http://world1.example:43595/scape_main.mid.gz']);
    expect(played()).toEqual([1]);
    bridge.stop();
});

test('a file the server already decoded plays as it is', async () => {
    serve({ 'scape_main.mid.gz': midi(1) }, false);
    const page = applet();
    const { bridge, played } = start(page);
    page.tunes.push('scape_main.mid.gz');
    await sleep(150);
    expect(played()).toEqual([1]);
    bridge.stop();
});

test('a jingle pauses the song, which starts again after the jingle length', async () => {
    serve({ 'song.mid.gz': midi(1), 'levelup.mid.gz': midi(2) });
    const page = applet();
    const { bridge, played } = start(page);
    page.tunes.push('song.mid.gz');
    await sleep(120);
    page.jingles.push('levelup.mid.gz');
    await sleep(100);
    expect(played()).toEqual([1, 2]);
    await sleep(200);
    expect(played()).toEqual([1, 2, 1]);
    bridge.stop();
});

test('a song asked for during a jingle waits for it to end', async () => {
    serve({ 'song.mid.gz': midi(1), 'other.mid.gz': midi(3), 'levelup.mid.gz': midi(2) });
    const page = applet();
    page.jingleLength = 250;
    const { bridge, played } = start(page);
    page.jingles.push('levelup.mid.gz');
    await sleep(100);
    page.tunes.push('other.mid.gz');
    await sleep(60);
    expect(played()).toEqual([2]);
    await sleep(250);
    expect(played()).toEqual([2, 3]);
    bridge.stop();
});

test('null.mid.gz stops the music and no song comes back after a jingle', async () => {
    serve({ 'song.mid.gz': midi(1), 'levelup.mid.gz': midi(2) });
    const page = applet();
    const { bridge, played } = start(page);
    page.tunes.push('song.mid.gz');
    await sleep(120);
    page.jingles.push('levelup.mid.gz');
    await sleep(80);
    page.tunes.push('null.mid.gz');
    await sleep(250);
    expect(played()).toEqual([1, 2, 'stop']);
    bridge.stop();
});

test('a missing file plays nothing', async () => {
    serve({});
    const page = applet();
    const { bridge, played } = start(page);
    page.tunes.push('gone.mid.gz');
    await sleep(120);
    expect(played()).toEqual([]);
    bridge.stop();
});
