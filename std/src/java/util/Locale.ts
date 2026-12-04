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
