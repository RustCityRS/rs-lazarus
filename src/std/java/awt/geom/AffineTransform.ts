// Copied by rs-lazarus from its std/src/java/awt/geom/AffineTransform.ts into the Old School
// RuneScape (rev 222) client (built 2024-05-21), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

// java.awt.geom.AffineTransform
export class AffineTransform {
    // java.awt.geom.AffineTransform.m00, m10, m01, m11, m02, m12:D
    m00 = 1;
    m10 = 0;
    m01 = 0;
    m11 = 1;
    m02 = 0;
    m12 = 0;

    // java.awt.geom.AffineTransform.translate(DD)V
    translate(x: number, y: number): void {
        this.m02 += x * this.m00 + y * this.m01;
        this.m12 += x * this.m10 + y * this.m11;
    }

    // java.awt.geom.AffineTransform.rotate(DDD)V
    rotate(theta: number, anchorX: number, anchorY: number): void {
        this.translate(anchorX, anchorY);
        const sin = Math.sin(theta);
        const { m00, m10, m01, m11 } = this;
        if (Math.abs(sin) === 1) {
            this.m00 = sin * m01;
            this.m01 = -sin * m00;
            this.m10 = sin * m11;
            this.m11 = -sin * m10;
        } else {
            const cos = Math.cos(theta);
            if (cos === -1) {
                this.m00 = -m00;
                this.m11 = -m11;
                if (m01 !== 0 || m10 !== 0) {
                    this.m01 = -m01;
                    this.m10 = -m10;
                }
            } else if (cos !== 1) {
                this.m00 = cos * m00 + sin * m01;
                this.m01 = -sin * m00 + cos * m01;
                this.m10 = cos * m10 + sin * m11;
                this.m11 = -sin * m10 + cos * m11;
            }
        }
        this.translate(-anchorX, -anchorY);
    }

    // java.awt.geom.AffineTransform.setTransform(Ljava/awt/geom/AffineTransform;)V
    setTransform(other: AffineTransform): void {
        this.m00 = other.m00;
        this.m10 = other.m10;
        this.m01 = other.m01;
        this.m11 = other.m11;
        this.m02 = other.m02;
        this.m12 = other.m12;
    }

    /** Concatenates this Java 2D transform onto a canvas drawing context. */
    $apply(ctx: CanvasRenderingContext2D): void {
        ctx.transform(this.m00, this.m10, this.m01, this.m11, this.m02, this.m12);
    }
}
