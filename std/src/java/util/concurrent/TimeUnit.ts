// java.util.concurrent.TimeUnit
export class TimeUnit {
    // java.util.concurrent.TimeUnit.MILLISECONDS:Ljava/util/concurrent/TimeUnit;
    static readonly MILLISECONDS = new TimeUnit();

    // java.util.concurrent.TimeUnit.toMillis(J)J
    toMillis(duration: bigint): bigint {
        return duration;
    }
}
