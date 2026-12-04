import { expect, test } from 'bun:test';
import { runInNewContext } from 'node:vm';
import { PcmMessage, pcmWorkletSource, type FromPcmWorklet, type ToPcmWorklet } from '../src/web/pcm-worklet';

test('the baked PCM worklet accepts numeric commands and reports played frames', () => {
    const replies: FromPcmWorklet[] = [];
    const link = {
        onmessage: (_event: { data: ToPcmWorklet }) => {},
        postMessage: (message: FromPcmWorklet) => replies.push(message),
    };
    interface Mixer {
        port: { onmessage(event: { data: { port: typeof link } }): void };
        process(inputs: unknown[], outputs: Float32Array[][]): boolean;
    }
    let Mixer!: new () => Mixer;
    runInNewContext(pcmWorkletSource('test-mixer'), {
        AudioWorkletProcessor: class {
            port = {};
        },
        registerProcessor(name: string, ctor: typeof Mixer) {
            expect(name).toBe('test-mixer');
            Mixer = ctor;
        },
        sampleRate: 48000,
        currentTime: 1,
    });
    const mixer = new Mixer();
    mixer.port.onmessage({ data: { port: link } });
    link.onmessage({ data: { t: PcmMessage.Open, id: 7, rate: 48000 } });
    link.onmessage({ data: { t: PcmMessage.Pcm, id: 7, frames: new Float32Array(4096).fill(1) } });
    const output = new Float32Array(1024);
    expect(mixer.process([], [[output]])).toBe(true);
    expect(output[1000]).toBeCloseTo(1);
    expect(replies).toEqual([{ t: PcmMessage.Played, lines: [{ id: 7, played: 1024 }], time: 1 }]);
    link.onmessage({ data: { t: PcmMessage.Flush, id: 7 } });
    link.onmessage({ data: { t: PcmMessage.Close, id: 7 } });
});
