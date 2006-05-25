// Copied by rs-lazarus from its std/src/sun/audio/AudioPlayer.ts into the RuneScape Classic (rev
// 203.2) client (built 2006-05-25), decompiled to TypeScript on 2026-12-09. Do not edit:
// regenerating the client overwrites this file. To fix a problem, push the change to rs-lazarus's
// main branch: https://github.com/RustCityRS/rs-lazarus

import type { InputStream } from '../../java/io/InputStream';

// sun.audio.AudioPlayer
export class AudioPlayer {
    // sun.audio.AudioPlayer.player:Lsun/audio/AudioPlayer;
    static readonly player: AudioPlayer = new AudioPlayer();

    // sun.audio.AudioPlayer.start(Ljava/io/InputStream;)V
    start(_stream: InputStream | null): void {
    }

    // sun.audio.AudioPlayer.stop(Ljava/io/InputStream;)V
    stop(_stream: InputStream | null): void {
    }
}
