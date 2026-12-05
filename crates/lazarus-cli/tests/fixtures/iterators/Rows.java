import java.util.ArrayList;
import java.util.HashMap;
import java.util.Iterator;
import java.util.LinkedList;
import java.util.List;
import java.util.Map;

@SuppressWarnings({"rawtypes", "unchecked"})
final class Rows {
    final Map index = new HashMap();
    Iterator matches;

    void store(int key, int[] ids) {
        List group = new ArrayList();
        for (int id : ids) {
            group.add(Integer.valueOf(id));
        }
        index.put(Integer.valueOf(key), group);
    }

    List lookup(int key) {
        return (List) index.get(Integer.valueOf(key));
    }

    void filter(int key, int keep) {
        List copy = new LinkedList(lookup(key));
        copy.retainAll(lookup(keep));
        matches = copy.iterator();
    }

    static int firstMatch() {
        Rows rows = new Rows();
        rows.store(1, new int[] { 3, 7 });
        rows.store(2, new int[] { 7 });
        rows.filter(1, 2);
        return ((Integer) rows.matches.next()).intValue();
    }
}

@SuppressWarnings({"rawtypes", "unchecked"})
final class AliasedRows {
    final Map index = new HashMap();

    AliasedRows() {
        List group = new ArrayList();
        group.add(Integer.valueOf(1));
        index.put("rows", group);
    }

    Object leak() {
        return index.get("rows");
    }

    Iterator iterator() {
        return ((List) index.get("rows")).iterator();
    }

    static int polluted() {
        AliasedRows rows = new AliasedRows();
        ((List) rows.leak()).add("foreign");
        Iterator it = rows.iterator();
        it.next();
        try {
            return ((Integer) it.next()).intValue();
        } catch (ClassCastException ex) {
            return -5;
        }
    }
}
