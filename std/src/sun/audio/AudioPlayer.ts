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
