import { IllegalArgumentException } from '../lang/IllegalArgumentException';
import { AbstractList } from './AbstractList';

// java.util.ArrayList
export class ArrayList<T = unknown> extends AbstractList<T> {
    // java.util.ArrayList.<init>()V
    // java.util.ArrayList.<init>(I)V
    constructor(capacity = 10) {
        super();
        if (capacity < 0) throw new IllegalArgumentException('Negative capacity');
    }
}
