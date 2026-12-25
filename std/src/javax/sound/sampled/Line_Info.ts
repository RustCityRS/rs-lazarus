import type { Class } from '../../../java/lang/Class';

// javax.sound.sampled.Line$Info
export class Line_Info {
    // javax.sound.sampled.Line$Info.<init>(Ljava/lang/Class;)V
    constructor(public lineClass: Class | null = null) {}

    // javax.sound.sampled.Line$Info.<init>(Ljava/lang/Class;)V
    $jdkInit(lineClass?: Class | null): void {
        if (lineClass !== undefined) {
            this.lineClass = lineClass;
        }
    }
}
