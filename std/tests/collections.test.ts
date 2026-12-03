import { expect, test } from 'bun:test';
import { ConcurrentModificationException } from '../src/java/util/ConcurrentModificationException';
import { HashMap } from '../src/java/util/HashMap';
import { HashSet } from '../src/java/util/HashSet';
import { Hashtable } from '../src/java/util/Hashtable';
import { Vector } from '../src/java/util/Vector';
import { ConcurrentLinkedQueue } from '../src/java/util/concurrent/ConcurrentLinkedQueue';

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
