import java.util.Iterator;
import java.util.ListIterator;

final class Skill {
    final int level;

    Skill(int level) {
        this.level = level;
    }
}

@SuppressWarnings("rawtypes")
class SkillRows implements Iterable {
    final Skill[] skills;

    SkillRows(Skill[] skills) {
        this.skills = skills;
    }

    public Iterator iterator() {
        return new SkillCursor(skills);
    }
}

final class InheritedSkillRows extends SkillRows {
    InheritedSkillRows(Skill[] skills) {
        super(skills);
    }
}

@SuppressWarnings("rawtypes")
final class SkillCursor implements Iterator {
    final Skill[] skills;
    int index;

    SkillCursor(Skill[] skills) {
        this.skills = skills;
    }

    public boolean hasNext() {
        return index < skills.length;
    }

    public Object next() {
        return skills[index++];
    }

    public void remove() {
        throw new UnsupportedOperationException();
    }
}

final class Page {
    final int size;

    Page(int size) {
        this.size = size;
    }
}

interface Source<E> extends Iterable<E> {
    Iterator<E> iterator();
}

interface PageSource extends Source<Page> {
}

@SuppressWarnings({"unchecked", "rawtypes"})
final class UncheckedSource<E> implements Source<E> {
    public Iterator<E> iterator() {
        return (Iterator) new PageCursor(new Page(3));
    }
}

final class Pages implements PageSource {
    final Page first;

    Pages(Page first) {
        this.first = first;
    }

    public PageCursor iterator() {
        return new PageCursor(first);
    }
}

final class PageCursor implements Iterator<Page> {
    private Page remaining;

    PageCursor(Page first) {
        remaining = first;
    }

    public boolean hasNext() {
        return remaining != null;
    }

    public Page next() {
        Page page = remaining;
        remaining = null;
        return page;
    }

    public void remove() {
        throw new UnsupportedOperationException();
    }
}

final class SingleCursor<E> implements Iterator<E> {
    final E element;

    SingleCursor(E element) {
        this.element = element;
    }

    public E next() {
        return element;
    }

    public boolean hasNext() {
        return true;
    }

    public void remove() {
        throw new UnsupportedOperationException();
    }
}

@SuppressWarnings("rawtypes")
final class WaitingRows implements Iterable {
    final Skill skill;

    WaitingRows(Skill skill) {
        this.skill = skill;
    }

    public Iterator iterator() {
        return new WaitingCursor(skill);
    }
}

@SuppressWarnings("rawtypes")
final class WaitingCursor implements Iterator {
    final Skill skill;

    WaitingCursor(Skill skill) {
        this.skill = skill;
    }

    public boolean hasNext() {
        return true;
    }

    public Object next() {
        try {
            Thread.sleep(1L);
        } catch (InterruptedException interrupted) {
            return null;
        }
        return skill;
    }

    public void remove() {
        throw new UnsupportedOperationException();
    }
}

@SuppressWarnings("rawtypes")
final class MixedCursor implements Iterator {
    private final Object[] values;
    private int index;

    MixedCursor(Object[] values) {
        this.values = values;
    }

    public boolean hasNext() {
        return index < values.length;
    }

    public Object next() {
        return values[index++];
    }

    public void remove() {
        throw new UnsupportedOperationException();
    }
}

@SuppressWarnings("rawtypes")
final class ArrayRows implements Iterable {
    final Skill[] skills;

    ArrayRows(Skill[] skills) {
        this.skills = skills;
    }

    public Iterator iterator() {
        return new MixedCursor(skills);
    }
}

final class SignatureUse {
    final Iterable<Skill> rows;

    SignatureUse(Iterable<Skill> rows) {
        this.rows = rows;
    }

    Skill first() {
        return rows.iterator().next();
    }

    static ListIterator<Page> samePages(ListIterator<Page> pages) {
        return pages;
    }

    @SuppressWarnings({"rawtypes", "unchecked"})
    static Iterator<Skill> unchecked(Iterator raw) {
        return raw;
    }
}

final class Holder<E> {
    Iterator<E> current;

    Holder(Iterator<E> current) {
        this.current = current;
    }

    Iterator<E> iterator() {
        return current;
    }

    void replace(Iterable<E> source) {
        current = source.iterator();
    }

    void rewind(ListIterator<E> source) {
        current = source;
    }
}

@SuppressWarnings({"rawtypes", "unchecked"})
final class PageHolder<E extends Page> {
    Iterator<E> current;

    PageHolder(Iterator<E> current) {
        this.current = current;
    }

    void replace(Iterator<E> next) {
        current = next;
    }

    static int unchecked(Iterator raw) {
        PageHolder<Page> pages = new PageHolder(raw);
        PageHolder alias = pages;
        alias.current = raw;
        alias.replace(raw);
        try {
            return pages.current.next().size;
        } catch (ClassCastException ex) {
            return -6;
        }
    }
}

@SuppressWarnings("rawtypes")
public final class Probe {
    @SuppressWarnings({"unchecked", "rawtypes"})
    static int pollute() {
        Holder<Page> pages = new Holder<Page>(new PageCursor(new Page(1)));
        Holder raw = pages;
        raw.current = new SkillCursor(new Skill[] { new Skill(11) });
        raw.replace(new SkillRows(new Skill[] { new Skill(12) }));
        try {
            return pages.current.next().size;
        } catch (ClassCastException ex) {
            return -4;
        }
    }

    static WaitingRows waiting() {
        return new WaitingRows(new Skill(31));
    }

    static int[] observe() {
        SkillRows rows = new InheritedSkillRows(new Skill[] { new Skill(17), null, new Skill(23) });
        Iterator left = rows.iterator();
        Iterator right = rows.iterator();
        int[] values = new int[10];
        values[0] = ((Skill) left.next()).level;
        values[1] = ((Skill) right.next()).level;
        values[2] = left.next() == null ? 1 : 0;
        values[3] = ((Skill) left.next()).level;
        values[4] = left.hasNext() ? 1 : 0;
        Iterable<Page> pages = new Pages(new Page(8));
        values[5] = pages.iterator().next().size;
        Iterator mixed = new MixedCursor(new Object[] { new Skill(11), "foreign" });
        values[6] = ((Skill) mixed.next()).level;
        try {
            values[7] = ((Skill) mixed.next()).level;
        } catch (ClassCastException ex) {
            values[7] = -1;
        }
        Iterator<Skill> polluted = SignatureUse.unchecked(new MixedCursor(new Object[] { "foreign" }));
        try {
            values[8] = polluted.next().level;
        } catch (ClassCastException ex) {
            values[8] = -2;
        }
        Source<Skill> unchecked = new UncheckedSource<Skill>();
        try {
            values[9] = unchecked.iterator().next().level;
        } catch (ClassCastException ex) {
            values[9] = -3;
        }
        return values;
    }
}

final class Oracle {
    public static void main(String[] args) {
        for (int value : Probe.observe()) {
            System.out.println(value);
        }
        System.out.println(((Skill) Probe.waiting().iterator().next()).level);
        System.out.println(Probe.pollute());
        System.out.println(Rows.firstMatch());
        System.out.println(AliasedRows.polluted());
        System.out.println(PageHolder.unchecked(new MixedCursor(new Object[] { "foreign" })));
    }
}
