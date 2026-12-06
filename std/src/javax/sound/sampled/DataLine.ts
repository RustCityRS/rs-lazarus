import { Line } from './Line';

// javax.sound.sampled.DataLine
export abstract class DataLine extends Line {
    // javax.sound.sampled.DataLine.start()V
    abstract start(): void;

    // javax.sound.sampled.DataLine.stop()V
    abstract stop(): void;

    // javax.sound.sampled.DataLine.flush()V
    abstract flush(): void;

    // javax.sound.sampled.DataLine.drain()V
    abstract drain(): void;

    // javax.sound.sampled.DataLine.available()I
    abstract available(): number;
}
