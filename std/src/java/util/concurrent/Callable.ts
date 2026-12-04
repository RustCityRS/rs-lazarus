// java.util.concurrent.Callable
export interface Callable<T = unknown> {
    // java.util.concurrent.Callable.call()Ljava/lang/Object;
    call(): T | Promise<T>;
}
