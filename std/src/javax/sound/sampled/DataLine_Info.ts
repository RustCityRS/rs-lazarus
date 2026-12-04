import type { Class } from '../../../java/lang/Class';
import type { AudioFormat } from './AudioFormat';
import { Line_Info } from './Line_Info';

// javax.sound.sampled.DataLine$Info
export class DataLine_Info extends Line_Info {
    public format: AudioFormat | null = null;
    // javax.sound.sampled.DataLine$Info.maxBufferSize:I
    public maxBufferSize = 0;

    // javax.sound.sampled.DataLine$Info.<init>(Ljava/lang/Class;Ljavax/sound/sampled/AudioFormat;I)V
    constructor(lineClass?: Class | null, format?: AudioFormat | null, bufferSize?: number) {
        super(lineClass ?? null);
        this.format = format ?? null;
        this.maxBufferSize = (bufferSize ?? 0) | 0;
    }

    // javax.sound.sampled.DataLine$Info.<init>(Ljava/lang/Class;Ljavax/sound/sampled/AudioFormat;)V
    // javax.sound.sampled.DataLine$Info.<init>(Ljava/lang/Class;Ljavax/sound/sampled/AudioFormat;I)V
    override $jdkInit(lineClass?: Class | null, format?: AudioFormat | null, bufferSize?: number): void {
        super.$jdkInit(lineClass);
        if (format !== undefined) {
            this.format = format;
        }
        if (bufferSize !== undefined) {
            this.maxBufferSize = bufferSize | 0;
        }
    }
}
