// javax.sound.sampled.Mixer$Info
export class Mixer_Info {
    // javax.sound.sampled.Mixer$Info.name:Ljava/lang/String;
    private readonly name: string;

    // Constructs a javax.sound.sampled.Mixer$Info from the available mixer name.
    constructor(name: string) {
        this.name = name;
    }

    // javax.sound.sampled.Mixer$Info.getName()Ljava/lang/String;
    getName(): string {
        return this.name;
    }
}
