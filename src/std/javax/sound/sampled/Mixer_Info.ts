// Copied by rs-lazarus from its std/src/javax/sound/sampled/Mixer_Info.ts into the Old School
// RuneScape (rev 115) client (built 2016-06-03), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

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
