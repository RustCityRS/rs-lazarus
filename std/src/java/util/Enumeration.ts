// java.util.Enumeration
export interface Enumeration<T = unknown> {
    // java.util.Enumeration.hasMoreElements()Z
    hasMoreElements(): boolean;
    // java.util.Enumeration.nextElement()Ljava/lang/Object;
    nextElement(): T | null;
}
