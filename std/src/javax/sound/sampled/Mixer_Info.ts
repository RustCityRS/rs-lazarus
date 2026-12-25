// javax.sound.sampled.Mixer$Info
export class Mixer_Info {
    // Constructs a javax.sound.sampled.Mixer$Info from the available mixer name.
    constructor(private readonly name: string) {}

    // javax.sound.sampled.Mixer$Info.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }
}
