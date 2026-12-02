import type { Collection } from './Collection';

// java.util.List
export interface List extends Collection {
    // java.util.List.get(I)Ljava/lang/Object;
    get(index: number): unknown;
    // java.util.List.addAll(Ljava/util/Collection;)Z
    addAll(c: Collection | null): boolean;
}
