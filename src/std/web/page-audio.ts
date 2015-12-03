// Copied by rs-lazarus from its std/src/web/page-audio.ts into the Old School RuneScape (rev 102)
// client (built 2015-12-03), decompiled to TypeScript on 2026-12-25. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// The page's audio for a client running in a worker: the AudioContext with the PCM worklet the
// worker writes `SourceDataLine` samples to (`pcm-context.ts`), and a player for old clients'
// signlink music and effects on the same context.

import { SignlinkAudioPlayer } from './audio';
import type { SignlinkAudioCommand } from './page-link';
import { PcmContext } from './pcm-context';

export class PageAudio {
    private readonly pcm: PcmContext;
    private signlink: SignlinkAudioPlayer | null = null;

    /** `sendPort` passes the worker its end of the channel to the worklet. */
    constructor(sendPort: (port: MessagePort) => void) {
        this.pcm = new PcmContext(sendPort, (ctx) => this.signlink?.setContext(ctx));
    }

    start(): void {
        this.pcm.start();
    }

    signlinkCommand(cmd: SignlinkAudioCommand): void {
        if (this.signlink === null) {
            this.signlink = new SignlinkAudioPlayer();
            const ctx = this.pcm.context;
            if (ctx !== null) {
                this.signlink.setContext(ctx);
            }
        }
        this.signlink.handle(cmd);
    }
}
