import { EmptyStackException } from './EmptyStackException';
import { Vector } from './Vector';

// java.util.Stack
export class Stack<T = unknown> extends Vector<T> {
    // java.util.Stack.push(Ljava/lang/Object;)Ljava/lang/Object;
    push(value: T | null): T | null {
        this.addElement(value);
        return value;
    }

    // java.util.Stack.pop()Ljava/lang/Object;
    pop(): T | null {
        if (this.isEmpty()) {
            throw new EmptyStackException();
        }
        this.version++;
        return this.items.pop()!;
    }
}
