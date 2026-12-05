abstract class Event {
    public int eventType;
    public int nativeValue;

    public Event(int eventType) {
        this.eventType = eventType;
    }

    abstract int result();
}

class EventSource {
    public static native Event[] poll();
}

abstract class EmptyBase {
    static int constructions;

    protected EmptyBase() {
        constructions++;
    }
}

final class EmptyEvent extends EmptyBase {
}

final class Report extends Event {
    public int payload;

    public Report(int eventType, int payload) {
        super(eventType);
        this.payload = payload;
    }

    void setPayload(int payload) {
        this.payload = payload;
    }

    @Override
    int result() {
        return eventType + payload;
    }
}

final class Reply extends Event {
    protected Reply(int eventType) {
        super(eventType);
    }

    @Override
    int result() {
        return eventType * 3;
    }
}

abstract class CallbackBase {
    int observedType;

    CallbackBase(int value) {
        update(value);
        observedType = value;
    }

    abstract void update(int value);
}

final class CallbackChild extends CallbackBase {
    int stored;
    boolean sawDefault;

    CallbackChild(int value) {
        super(value);
    }

    @Override
    void update(int value) {
        sawDefault = observedType == 0;
        stored = value;
    }
}

public class Probe {
    public static int eventTypeOf(Object event) {
        return ((Event) event).eventType;
    }

    public static EmptyEvent empty() {
        return new EmptyEvent();
    }

    public static int[] events(int value) {
        Report report = new Report(value, value + 7);
        int initial = report.result();
        report.setPayload(value - 9);
        Event reply = new Reply(value - 1);
        CallbackChild child = new CallbackChild(value + 12);
        return new int[] {
            report.eventType, initial, report.result(), report.nativeValue, reply.eventType, reply.result(),
            child.stored, child.observedType, child.sawDefault ? 1 : 0
        };
    }
}

class Oracle {
    public static void main(String[] args) {
        for (int value : Probe.events(Integer.parseInt(args[0]))) {
            System.out.println(value);
        }
    }
}
