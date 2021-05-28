// Copied by rs-lazarus from its std/src/java/util/Locale.ts into the Old School RuneScape (rev 197)
// client (built 2021-05-28), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// java.util.Locale
export class Locale {
    // java.util.Locale.ENGLISH:Ljava/util/Locale;
    static readonly ENGLISH = new Locale('en');
    readonly tag: string;

    // java.util.Locale.<init>(Ljava/lang/String;)V
    // java.util.Locale.<init>(Ljava/lang/String;Ljava/lang/String;)V
    constructor(language: string | null, country?: string | null) {
        if (language === null || country === null) {
            throw new TypeError('NullPointerException');
        }
        this.tag = country ? language + '-' + country.toUpperCase() : language;
    }
}
