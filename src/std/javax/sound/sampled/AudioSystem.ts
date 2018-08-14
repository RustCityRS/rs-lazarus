// Copied by rs-lazarus from its std/src/javax/sound/sampled/AudioSystem.ts into the Old School
// RuneScape (rev 173) client (built 2018-08-14), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { DataLine_Info } from './DataLine_Info';
import type { Line_Info } from './Line_Info';
import { Mixer_Info } from './Mixer_Info';
import { SourceDataLine } from './SourceDataLine';

// javax.sound.sampled.AudioSystem
export class AudioSystem {
    private static readonly mixers: Array<Mixer_Info | null> = [new Mixer_Info('WebAudio')];

    // javax.sound.sampled.AudioSystem.getMixerInfo()[Ljavax/sound/sampled/Mixer$Info;
    static getMixerInfo(): Array<Mixer_Info | null> {
        return AudioSystem.mixers;
    }

    // javax.sound.sampled.AudioSystem.getLine(Ljavax/sound/sampled/Line$Info;)Ljavax/sound/sampled/Line;
    static getLine(info: Line_Info | null): SourceDataLine {
        if (info instanceof DataLine_Info) {
            return new SourceDataLine(info.format, info.maxBufferSize);
        }
        return new SourceDataLine(null, 8192);
    }
}
