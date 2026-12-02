// java.awt.Insets
export class Insets {
    // java.awt.Insets.top:I
    public top: number;
    // java.awt.Insets.left:I
    public left: number;
    // java.awt.Insets.bottom:I
    public bottom: number;
    // java.awt.Insets.right:I
    public right: number;

    // java.awt.Insets.<init>(IIII)V
    constructor(top: number = 0, left: number = 0, bottom: number = 0, right: number = 0) {
        this.top = top;
        this.left = left;
        this.bottom = bottom;
        this.right = right;
    }
}
