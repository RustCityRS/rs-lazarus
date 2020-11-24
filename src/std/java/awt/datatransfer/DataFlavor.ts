// Copied by rs-lazarus from its std/src/java/awt/datatransfer/DataFlavor.ts into the Old School
// RuneScape (rev 193) client (built 2020-11-24), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.awt.datatransfer.DataFlavor
export class DataFlavor {
    // java.awt.datatransfer.DataFlavor.stringFlavor:Ljava/awt/datatransfer/DataFlavor;
    static readonly stringFlavor: DataFlavor = new DataFlavor('application/x-java-serialized-object; class=java.lang.String', 'Unicode String');

    private readonly mimeType: string;
    private readonly humanPresentableName: string;

    // java.awt.datatransfer.DataFlavor.<init>(Ljava/lang/String;Ljava/lang/String;)V
    constructor(mimeType: string | null, humanPresentableName: string | null) {
        this.mimeType = mimeType ?? '';
        this.humanPresentableName = humanPresentableName ?? this.mimeType;
    }

    // java.awt.datatransfer.DataFlavor.getMimeType()Ljava/lang/String;
    getMimeType(): string {
        return this.mimeType;
    }

    // java.awt.datatransfer.DataFlavor.getHumanPresentableName()Ljava/lang/String;
    getHumanPresentableName(): string {
        return this.humanPresentableName;
    }
}
