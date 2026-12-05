interface Reader {
    int throughInterface(boolean pause) throws InterruptedException;
}

class Base {
    int twice(int value) {
        return value * 2;
    }
}

public class Probe extends Base implements Reader {
    int counter = 3;

    public static Probe make() {
        return new Child();
    }

    public int read(boolean pause) throws InterruptedException {
        if (pause) Thread.sleep(1);
        return super.twice(++counter);
    }

    public int throughInterface(boolean pause) throws InterruptedException {
        return read(pause);
    }

    public int overridden(boolean pause) throws InterruptedException {
        return read(pause);
    }

    public static int callInherited(Child child, boolean pause) throws InterruptedException {
        return child.read(pause);
    }
}

class Child extends Probe {
    public int read$steps(boolean pause) {
        return 99;
    }

    @Override
    public int overridden(boolean pause) throws InterruptedException {
        return super.overridden(pause) + 1;
    }
}
