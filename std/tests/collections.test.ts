import { expect, test } from 'bun:test';
import { ObjectOps, checkCastInterface } from '../src/jvm';
import { ArrayIndexOutOfBoundsException } from '../src/java/lang/ArrayIndexOutOfBoundsException';
import { ArrayStoreException } from '../src/java/lang/ArrayStoreException';
import { ClassCastException } from '../src/java/lang/ClassCastException';
import { Comparable } from '../src/java/lang/Comparable';
import { Integer } from '../src/java/lang/Integer';
import { IllegalArgumentException } from '../src/java/lang/IllegalArgumentException';
import { Long } from '../src/java/lang/Long';
import { NullPointerException } from '../src/java/lang/NullPointerException';
import { System } from '../src/java/lang/System';
import { UnsupportedOperationException } from '../src/java/lang/UnsupportedOperationException';
import { ArrayList } from '../src/java/util/ArrayList';
import { Arrays } from '../src/java/util/Arrays';
import { Collections } from '../src/java/util/Collections';
import { ConcurrentModificationException } from '../src/java/util/ConcurrentModificationException';
import { HashMap } from '../src/java/util/HashMap';
import { HashSet } from '../src/java/util/HashSet';
import { Hashtable } from '../src/java/util/Hashtable';
import { LinkedList } from '../src/java/util/LinkedList';
import { LinkedHashMap } from '../src/java/util/LinkedHashMap';
import { Map_Entry } from '../src/java/util/Map_Entry';
import { NoSuchElementException } from '../src/java/util/NoSuchElementException';
import { Vector } from '../src/java/util/Vector';
import { ConcurrentLinkedQueue } from '../src/java/util/concurrent/ConcurrentLinkedQueue';
import { Executors } from '../src/java/util/concurrent/Executors';
import { AtomicReference } from '../src/java/util/concurrent/atomic/AtomicReference';

test('read-only lists track their backing list and block both iterator mutations', () => {
    const list = new LinkedList<Integer>();
    const view = Collections.unmodifiableList(list);
    expect(() => Collections.unmodifiableList(null)).toThrow(NullPointerException);
    expect(() => list.removeFirst()).toThrow(NoSuchElementException);
    list.addLast(null);
    list.addLast(Integer.valueOf(900));
    list.addLast(Integer.valueOf(900));
    expect(view.indexOf(Integer.valueOf(900))).toBe(1);
    expect(view.indexOf(null)).toBe(0);
    expect(view.subList(1, 3).indexOf(Integer.valueOf(900))).toBe(0);
    expect(view.indexOf(Integer.valueOf(901))).toBe(-1);
    const target = [1, 2, 3, 4, 5];
    expect(view.toArray(target)).toBe(target);
    expect(target[3]).toBeNull();
    const it = view.iterator();
    expect(it.next()).toBeNull();
    expect(() => it.remove()).toThrow(UnsupportedOperationException);
    const bidirectional = view.listIterator();
    bidirectional.next();
    expect(bidirectional.previous()).toBeNull();
    expect(() => bidirectional.add(null)).toThrow(UnsupportedOperationException);
    expect(() => view.removeValue(Integer.valueOf(901))).toThrow(UnsupportedOperationException);
    expect(() => view.subList(0, 0).clear()).toThrow(UnsupportedOperationException);
    expect(list.removeFirst()).toBeNull();
    expect(view.size()).toBe(2);
    expect(view.indexOf(null)).toBe(-1);
});

test('fixed pools queue work beyond the configured concurrency and share atomic references', async () => {
    expect(() => Executors.newFixedThreadPool(0)).toThrow(IllegalArgumentException);
    const pool = Executors.newFixedThreadPool(2);
    const reference = new AtomicReference<object>();
    expect(reference.get()).toBeNull();
    const started: number[] = [];
    let release!: () => void;
    const gate = new Promise<void>(resolve => { release = resolve; });
    let bothRunning!: () => void;
    const firstPair = new Promise<void>(resolve => { bothRunning = resolve; });
    const token = {};
    try {
        const tasks = [0, 1, 2].map(i => pool.submit({
            async call() {
                started.push(i);
                if (started.length === 2) {
                    bothRunning();
                }
                await gate;
                reference.set(token);
                return i;
            },
        }));
        await firstPair;
        expect(started).toEqual([0, 1]);
        release();
        expect(await Promise.all(tasks.map(task => task.get()))).toEqual([0, 1, 2]);
        expect(reference.get()).toBe(token);
    } finally {
        release();
        pool.shutdown();
    }
});

test('Collections.sort uses the signed natural order of boxed integers', () => {
    const sizes = new ArrayList<Integer>();
    for (const value of [10000, 20, 260]) {
        sizes.add(Integer.valueOf(value));
    }
    Collections.sort(sizes);
    expect(sizes.toArray().map(size => size!.intValue())).toEqual([20, 260, 10000]);

    const min = Integer.valueOf(-2147483648);
    const max = Integer.valueOf(2147483647);
    expect(min.compareTo(max)).toBe(-1);
    expect(max.compareTo(min)).toBe(1);
    expect(max.compareTo(new Integer(2147483647))).toBe(0);
    const erased: Comparable = max;
    expect(() => erased.compareTo(Long.valueOf(1n))).toThrow(ClassCastException);
    expect(() => max.compareTo(null)).toThrow(NullPointerException);
});

test('erased Comparable dispatch handles strings and enforces Java interface and bridge casts', () => {
    expect(Comparable.compareTo('az', 'aa')).toBe(25);
    expect(Comparable.compareTo('az', 'azbc')).toBe(-2);
    expect(Comparable.compareTo(Integer.valueOf(5), Integer.valueOf(3))).toBe(1);
    expect(() => Comparable.compareTo('5', Integer.valueOf(5))).toThrow(ClassCastException);
    expect(() => Comparable.compareTo(Integer.valueOf(5), '5')).toThrow(ClassCastException);
    expect(() => Comparable.compareTo({ compareTo: () => 0 }, '5')).toThrow(ClassCastException);
    expect(() => Comparable.compareTo(null, '5')).toThrow(NullPointerException);
    expect(() => Comparable.compareTo('5', null)).toThrow(NullPointerException);
});

test('a checked Comparable receiver is validated once and its argument still goes through the bridge', () => {
    let checks = 0;
    const receiver = new Proxy(Integer.valueOf(5), {
        get(target, key, receiver) {
            if (typeof key === 'symbol') {
                checks++;
            }
            return Reflect.get(target, key, receiver);
        },
    });
    const checked = checkCastInterface(receiver, Comparable);
    expect(Comparable.compareToChecked(checked, Integer.valueOf(3))).toBe(1);
    expect(() => Comparable.compareToChecked(checked, '3')).toThrow(ClassCastException);
    expect(checks).toBe(1);
    expect(Comparable.compareToChecked('az', 'aa')).toBe(25);
    expect(() => Comparable.compareToChecked('az', Integer.valueOf(3))).toThrow(ClassCastException);
    expect(() => Comparable.compareToChecked(null, 'az')).toThrow(NullPointerException);
});

test('java.util.Arrays.hashCode(float[]) matches Java 8 for signed zero and noncanonical NaNs', () => {
    const bits = Uint32Array.of(
        0x7fc00000, 0xffa13371, 0x80000000, 0, 0xff800000, 0x7f800000,
        1, 0x00800000, 0x7f812345, 0x12345678, 0x13572468, 0x3fc00000,
    );
    expect(Arrays.hashCode(new Float32Array(bits.buffer))).toBe(-289546192);
    expect(Arrays.hashCode(null)).toBe(0);
    expect(Arrays.hashCode(new Float32Array())).toBe(1);
});

test('System.arraycopy preserves raw float bits across overlapping primitive arrays', () => {
    const initial = [0x7f800123, 0x80000000, 0xffc54321, 0x3f800000, 0];
    const words = Uint32Array.from(initial);
    const floats = new Float32Array(words.buffer);
    System.arraycopy(floats, 0, floats, 1, 4);
    expect(Array.from(words)).toEqual([initial[0], ...initial.slice(0, 4)]);
    words.set(initial);
    System.arraycopy(floats.subarray(1), 0, floats.subarray(0, 4), 0, 4);
    expect(Array.from(words)).toEqual([...initial.slice(1), initial[4]]);
    words.set(initial);
    System.arraycopy(floats.subarray(0, 4), 1, floats.subarray(2), 0, 3);
    expect(Array.from(words)).toEqual([...initial.slice(0, 2), ...initial.slice(1, 4)]);
    const longs = new BigInt64Array(3);
    System.arraycopy(BigInt64Array.of(-1n, 0x7fffffffffffffffn), 0, longs, 1, 2);
    System.arraycopy(longs, 3, longs, 3, 0);
    expect(Array.from(longs)).toEqual([0n, -1n, 0x7fffffffffffffffn]);
    expect(() => System.arraycopy(longs, 1, longs, 0, 3)).toThrow(ArrayIndexOutOfBoundsException);
    expect(() => System.arraycopy(longs, 0, floats, 0, 0)).toThrow(ArrayStoreException);
});

test('map views track replacements, removals and structural changes', () => {
    for (const map of [new HashMap<string, number>(), new Hashtable<string, number>()]) {
        const keys = map.keySet();
        const values = map.values();
        const entries = map.entrySet();
        map.put('first', 1);
        expect(map.get(42)).toBeNull();
        expect(map.remove({})).toBeNull();
        expect(map.size()).toBe(1);
        const it = entries.iterator();
        const entry = it.next()!;
        expect(entry.getKey()).toBe('first');
        expect(entry.setValue(2)).toBe(1);
        expect(map.get('first')).toBe(2);
        map.put('first', 3);
        expect(entry.getValue()).toBe(3);
        expect(values.toArray()).toEqual([3]);
        const copy = new HashMap<string, number>();
        copy.putAll(map);
        expect(copy.entrySet().contains(entry)).toBe(true);
        it.remove();
        expect(keys.isEmpty()).toBe(true);
        expect(copy.get('first')).toBe(3);
        map.put('a', 1);
        const stale = keys.iterator();
        map.put('b', 2);
        expect(() => stale.next()).toThrow(ConcurrentModificationException);
        expect(keys.remove('b')).toBe(true);
        expect(map.size()).toBe(1);
    }
});

test('map entries and read-only wrappers pass the nominal Map.Entry cast', () => {
    const impostor = { getKey: () => 'key', getValue: () => 'value', setValue: () => null };
    expect(() => checkCastInterface(impostor, Map_Entry)).toThrow(ClassCastException);
    for (const map of [new HashMap<string, string>(), new LinkedHashMap<string, string>(), new Hashtable<string, string>()]) {
        map.put('key', 'value');
        const entry = map.entrySet().iterator().next()!;
        const view = Collections.unmodifiableMap(map).entrySet();
        expect(checkCastInterface(entry, Map_Entry)).toBe(entry);
        for (const wrapper of [view.iterator().next()!, view.toArray()![0]!]) {
            expect(checkCastInterface(wrapper, Map_Entry)).toBe(wrapper);
            expect(ObjectOps.equals(wrapper, entry)).toBe(true);
            expect(ObjectOps.equals(entry, wrapper)).toBe(true);
            expect(ObjectOps.equals(entry, impostor)).toBe(false);
            expect(ObjectOps.hashCode(wrapper)).toBe(ObjectOps.hashCode(entry));
            expect(() => wrapper.setValue('rejected')).toThrow(UnsupportedOperationException);
            expect(wrapper.getValue()).toBe(map.get('key'));
            map.put('key', 'changed');
            expect(wrapper.getValue()).toBe('changed');
        }
        expect(view.contains(entry)).toBe(true);
        expect(view.contains(impostor)).toBe(false);
    }
});

test('sets deduplicate nulls, queues consume values, and vector enumerations see appends', () => {
    const set = new HashSet<string>();
    expect(set.add(null)).toBe(true);
    expect(set.add(null)).toBe(false);
    const it = set.iterator();
    expect(it.next()).toBeNull();
    it.remove();
    expect(set.isEmpty()).toBe(true);

    const vector = new Vector<string>();
    vector.addElement('second');
    vector.insertElementAt('first', 0);
    const enumeration = vector.elements();
    expect(enumeration.nextElement()).toBe('first');
    vector.addElement('third');
    expect(enumeration.nextElement()).toBe('second');
    expect(enumeration.nextElement()).toBe('third');
    expect(enumeration.hasMoreElements()).toBe(false);

    const queue = new ConcurrentLinkedQueue<string>();
    expect(queue.addAll(vector)).toBe(true);
    expect(queue.peek()).toBe('first');
    expect(queue.poll()).toBe('first');
    expect(queue.toArray()).toEqual(['second', 'third']);
    expect(() => queue.offer(null)).toThrow();
});
