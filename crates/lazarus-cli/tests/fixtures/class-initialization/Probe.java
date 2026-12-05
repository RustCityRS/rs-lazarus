class A {
    static int value;
    static {
        Trace.recordMutual(1);
        value = B.value + 1;
    }
}

class B {
    static int value;
    static {
        Trace.recordMutual(2);
        value = A.value + 2;
    }
}

class C {
    static int value;
    static {
        Trace.recordIndependent(1);
        value = 1;
    }
}

class D {
    static int value;
    static {
        Trace.recordIndependent(2);
        value = 2;
    }
}

class Trace {
    static int mutual;
    static int independent;
    static int input;
    static int tableInitializations;
    static int order;

    static void recordMutual(int digit) {
        mutual = mutual * 10 + digit;
    }

    static void recordIndependent(int digit) {
        independent = independent * 10 + digit;
    }

    static int mark(int digit) {
        order = order * 10 + digit;
        return digit;
    }

    static int argument(boolean fail) {
        mark(1);
        if (fail) {
            throw new IllegalArgumentException();
        }
        return 7;
    }
}

class Snapshot {
    static int value = Trace.input;
}

class TableOwner {
    static int[] table = new int[2];
    static {
        Trace.tableInitializations++;
        for (int i = 0; i < table.length; i++) {
            table[i] = 7 + i;
        }
    }
}

class SeededTable {
    static int[] table = new int[2];
    static {
        for (int i = 0; i < table.length; i++) {
            table[i] = Trace.input + i;
        }
    }
}

class Active {
    static int value = Trace.mark(2);
    final int result;

    Active(int arg) {
        result = Trace.mark(3) + arg;
    }

    static int consume(int arg) {
        return Trace.mark(3) + arg;
    }
}

class Child extends Active {
    static int count;

    Child(int arg) {
        super(arg);
    }
}

class ArgumentSink {
    ArgumentSink(int unused) {}

    static void discard(int unused) {}
}

interface WithDefault {
    int state = Trace.mark(2);

    // Even an uncalled default method removed from the output triggers initialization.
    default int a() {
        return state;
    }
}

interface InheritsDefault extends WithDefault {
    int extra = Trace.mark(3);
}

interface Marker {
    int marker = Trace.mark(4);
}

class ImplementsDefault implements InheritsDefault, Marker {
    static int count;
}

public class Probe {
    public static int[] observeMutual(boolean aFirst) {
        int before = Trace.mutual;
        int first = aFirst ? A.value : B.value;
        return new int[] { before, first, A.value, B.value, Trace.mutual };
    }

    public static int[] observeIndependent(boolean cFirst) {
        int before = Trace.independent;
        int first = cFirst ? C.value : D.value;
        return new int[] { before, first, C.value, D.value, Trace.independent };
    }

    public static int[] observeSnapshot(boolean writeFirst) {
        if (writeFirst) Trace.input = 37;
        int first = Snapshot.value;
        Trace.input = 71;
        return new int[] { first, Trace.input, Snapshot.value };
    }

    public static int[] observeRelocatedTable(boolean writeFirst) {
        int before = Trace.tableInitializations;
        if (writeFirst) TableOwner.table = new int[] { 31, 37 };
        return new int[] { before, TableOwner.table[1], Trace.tableInitializations };
    }

    public static int[] observeMovedInitializer(boolean writeFirst) {
        if (writeFirst) Trace.input = 41;
        int first = SeededTable.table[0];
        Trace.input = 71;
        return new int[] { first, SeededTable.table[1] };
    }

    public static int[] observeStaticAssignment(boolean fail) {
        try {
            Active.value = Trace.argument(fail);
        } catch (IllegalArgumentException expected) {
            // A failed right-hand side never executes the putstatic instruction.
        }
        int afterAssignment = Trace.order;
        return new int[] { afterAssignment, Active.value, Trace.order };
    }

    public static int[] observeStaticCall(boolean fail) {
        int result = -1;
        try {
            result = Active.consume(Trace.argument(fail));
        } catch (IllegalArgumentException expected) {
            // invokestatic runs only after its arguments are on the operand stack.
        }
        int afterCall = Trace.order;
        return new int[] { afterCall, result, Active.value, Trace.order };
    }

    public static int[] observeNew(boolean fail) {
        int result = -1;
        try {
            result = new Active(Trace.argument(fail)).result;
        } catch (IllegalArgumentException expected) {
            // new has initialized Active even when a constructor argument throws.
        }
        int afterNew = Trace.order;
        return new int[] { afterNew, result, Active.value, Trace.order };
    }

    public static int[] observeDiscardedField(boolean read) {
        if (read) {
            int ignored = Active.value;
        }
        return new int[] { Trace.order };
    }

    public static int[] observeUnusedConstructorArgument(boolean read) {
        if (read) {
            new ArgumentSink(Child.count);
        }
        return new int[] { Trace.order };
    }

    public static int[] observeUnusedMethodArgument(boolean read) {
        if (read) {
            ArgumentSink.discard(ImplementsDefault.count);
        }
        return new int[] { Trace.order };
    }

    public static int[] observePassiveLiteral(boolean child) {
        Class<?> type = child ? Child.class : Active.class;
        int isChild = type == Child.class ? 1 : 0;
        return new int[] { isChild, Trace.order, Active.value, Trace.order };
    }

    public static int[] observeChildField(boolean writeFirst) {
        if (writeFirst) {
            Child.count = Trace.argument(false);
        }
        int value = Child.count;
        return new int[] { value, Trace.order, Active.value, Trace.order };
    }

    public static int[] observeDefaultInterfaces(boolean writeFirst) {
        if (writeFirst) {
            ImplementsDefault.count = Trace.argument(false);
        }
        int count = ImplementsDefault.count;
        int afterClass = Trace.order;
        int inherited = InheritsDefault.extra;
        int afterInherited = Trace.order;
        return new int[] { count, afterClass, inherited, afterInherited, Marker.marker, Trace.order };
    }
}

class Oracle {
    public static void main(String[] args) throws ReflectiveOperationException {
        boolean leftFirst = Boolean.parseBoolean(args[1]);
        int[] values = (int[]) Probe.class.getMethod(args[0], boolean.class).invoke(null, leftFirst);
        for (int value : values) {
            System.out.println(value);
        }
    }
}
