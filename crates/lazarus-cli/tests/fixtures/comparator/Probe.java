import java.util.Arrays;
import java.util.Comparator;

final class Rank implements Comparable<Rank> {
    final int value;

    Rank(int value) {
        this.value = value;
    }

    @Override
    public int compareTo(Rank other) {
        Probe.trace = Probe.trace * 10 + 4;
        return other == null ? 1 : value - other.value;
    }
}

final class RankOrder implements Comparator<Rank> {
    final int direction;

    RankOrder(int direction) {
        this.direction = direction;
    }

    @Override
    public int compare(Rank left, Rank right) {
        Probe.trace = Probe.trace * 10 + 3;
        if (left == null) {
            return right == null ? 0 : -1;
        }
        return right == null ? 1 : (left.value - right.value) * direction;
    }
}

@SuppressWarnings("rawtypes")
final class RawOrder implements Comparator {
    @Override
    public int compare(Object left, Object right) {
        return left == right ? 0 : 7;
    }
}

// Models a client comparator after the obfuscator removes its generic Signature and bridge flag.
@SuppressWarnings("rawtypes")
final class ErasedRankOrder implements Comparator {
    @Override
    public int compare(Object left, Object right) {
        return compareRanks((Rank) left, (Rank) right, -1);
    }

    private int compareRanks(Rank left, Rank right, int direction) {
        return (left.value - right.value) * direction;
    }
}

@SuppressWarnings("rawtypes")
abstract class RawBaseOrder implements Comparator {
}

final class InheritedRankOrder extends RawBaseOrder {
    @Override
    public int compare(Object left, Object right) {
        return compareRanks((Rank) left, (Rank) right);
    }

    private int compareRanks(Rank left, Rank right) {
        return left.value - right.value;
    }
}

public class Probe {
    static int trace;
    public Comparator<Rank> order;

    public Probe(Comparator<Rank> order) {
        this.order = order;
    }

    public static Comparator<Rank> rankOrder() {
        return new RankOrder(1);
    }

    public int ordered(Rank left, Rank right) {
        return order.compare(left, right);
    }

    private Comparator<Rank> suppliedOrder() {
        trace = trace * 10 + 8;
        return order;
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public int[] rawView(int mode, boolean useFactory) {
        trace = 0;
        int result;
        try {
            if (useFactory) {
                result = ((Comparator) suppliedOrder()).compare(left(mode), right(mode));
            } else {
                result = ((Comparator) order).compare(left(mode), right(mode));
            }
        } catch (ClassCastException e) {
            result = -10;
        } catch (IllegalArgumentException e) {
            result = -20;
        } catch (NullPointerException e) {
            result = -30;
        }
        return new int[] { result, trace };
    }

    public static void sortRanks(Rank[] values, int direction) {
        Arrays.sort(values, new RankOrder(direction));
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public void sortRaw(Object[] values) {
        Arrays.sort(values, (Comparator) order);
    }

    public static int[] sorted(int direction) {
        Rank[] values = {new Rank(3), null, new Rank(1), new Rank(5)};
        sortRanks(values, direction);
        int[] result = new int[values.length];
        for (int i = 0; i < values.length; i++) {
            result[i] = values[i] == null ? -99 : values[i].value;
        }
        return result;
    }

    private static Object left(int mode) {
        trace = trace * 10 + 1;
        if (mode == 1 || mode == 3) {
            return new Object();
        }
        return mode == 4 || mode == 6 ? null : new Rank(8);
    }

    private static Object right(int mode) {
        trace = trace * 10 + 2;
        if (mode == 3) {
            throw new IllegalArgumentException();
        }
        if (mode == 2 || mode == 9) {
            return new Object();
        }
        return mode == 5 || mode == 6 ? null : new Rank(3);
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static int[] observe(int mode) {
        trace = 0;
        Comparator order = rankOrder();
        if (mode == 7) {
            order = new RawOrder();
        } else if (mode == 8) {
            order = new ErasedRankOrder();
        } else if (mode == 10) {
            order = new InheritedRankOrder();
        }
        int result;
        try {
            result = order.compare(left(mode), right(mode));
        } catch (ClassCastException e) {
            result = -10;
        } catch (IllegalArgumentException e) {
            result = -20;
        }
        return new int[] { result, trace };
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    public static int[] natural(int mode) {
        trace = 0;
        int result;
        try {
            if (mode == 9) {
                result = ((Rank) left(mode)).compareTo((Rank) right(mode));
            } else {
                result = ((Comparable) left(mode)).compareTo(right(mode));
            }
        } catch (ClassCastException e) {
            result = -10;
        } catch (NullPointerException e) {
            result = -30;
        }
        return new int[] { result, trace };
    }
}

class Oracle {
    public static void main(String[] args) {
        if (args.length != 0) {
            for (int value : Probe.sorted(Integer.parseInt(args[0]))) {
                System.out.println(value);
            }
            return;
        }
        for (int mode = 0; mode <= 10; mode++) {
            int[] values = Probe.observe(mode);
            int[] natural = Probe.natural(mode);
            Probe probe = new Probe(mode == 3 || mode == 6 ? null : Probe.rankOrder());
            int[] field = probe.rawView(mode, false);
            int[] factory = probe.rawView(mode, true);
            System.out.println(values[0] + "," + values[1] + "," + natural[0] + "," + natural[1]
                + "," + field[0] + "," + field[1] + "," + factory[0] + "," + factory[1]);
        }
    }
}
