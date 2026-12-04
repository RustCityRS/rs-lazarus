// java.util.TimeZone
export class TimeZone {
    // java.util.TimeZone.ID:Ljava/lang/String;
    public readonly id: string;
    public readonly utc: boolean;

    // Constructs a java.util.TimeZone from the host time zone ID and UTC flag.
    constructor(id: string, utc: boolean) {
        this.id = id;
        this.utc = utc;
    }

    // java.util.TimeZone.getTimeZone(Ljava/lang/String;)Ljava/util/TimeZone;
    static getTimeZone(id: string | null): TimeZone {
        const norm = (id ?? 'GMT').toUpperCase();
        return new TimeZone(norm, norm === 'GMT' || norm === 'UTC');
    }

    // java.util.TimeZone.getDefault()Ljava/util/TimeZone;
    static getDefault(): TimeZone {
        return new TimeZone('LOCAL', false);
    }
}
