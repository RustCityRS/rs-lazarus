// java.util.Map$Entry
export interface Map_Entry<K = unknown, V = unknown> {
    // java.util.Map$Entry.getKey()Ljava/lang/Object;
    getKey(): K | null;
    // java.util.Map$Entry.getValue()Ljava/lang/Object;
    getValue(): V | null;
    // java.util.Map$Entry.setValue(Ljava/lang/Object;)Ljava/lang/Object;
    setValue(value: V | null): V | null;
}
