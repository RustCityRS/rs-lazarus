// Copied by rs-lazarus from its std/src/web/canvas-bounds.ts into the Old School RuneScape (rev
// 167) client (built 2018-03-22), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating
// the client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

export interface CanvasRect {
    left: number;
    top: number;
    width: number;
    height: number;
}

/**
 * Computes the displayed pixel rectangle of a `<canvas>` in CSS viewport coordinates,
 * accounting for border, padding, `box-sizing`, and `object-fit: contain` letterboxing.
 */
export function canvasContentBounds(
    canvas: HTMLCanvasElement,
    cssArg?: CSSStyleDeclaration,
    /** the canvas's own size, when it cannot report it (its drawing moved to a worker) */
    size: { width: number; height: number } = canvas,
): CanvasRect {
    const bounds = canvas.getBoundingClientRect();
    if (cssArg === undefined && typeof getComputedStyle === 'undefined') {
        return {
            left: bounds.left,
            top: bounds.top,
            width: bounds.width,
            height: bounds.height,
        };
    }

    const css = cssArg ?? getComputedStyle(canvas);
    const borderLeft = parseFloat(css.borderLeftWidth) || 0;
    const borderTop = parseFloat(css.borderTopWidth) || 0;
    const borderRight = parseFloat(css.borderRightWidth) || 0;
    const borderBottom = parseFloat(css.borderBottomWidth) || 0;
    const padLeft = parseFloat(css.paddingLeft) || 0;
    const padTop = parseFloat(css.paddingTop) || 0;
    const padRight = parseFloat(css.paddingRight) || 0;
    const padBottom = parseFloat(css.paddingBottom) || 0;

    const insetLeft = borderLeft + padLeft;
    const insetTop = borderTop + padTop;
    const horizontal = insetLeft + borderRight + padRight;
    const vertical = insetTop + borderBottom + padBottom;

    let left = bounds.left;
    let top = bounds.top;
    let width = bounds.width;
    let height = bounds.height;

    if (horizontal !== 0 || vertical !== 0) {
        const borderBox = css.boxSizing === 'border-box';
        const cssW = parseFloat(css.width) || 0;
        const cssH = parseFloat(css.height) || 0;
        const boxW = cssW + (borderBox ? 0 : horizontal);
        const boxH = cssH + (borderBox ? 0 : vertical);
        const scaleX = boxW > 0 ? bounds.width / boxW : 1;
        const scaleY = boxH > 0 ? bounds.height / boxH : 1;
        left += insetLeft * scaleX;
        top += insetTop * scaleY;
        width = Math.max(0, bounds.width - horizontal * scaleX);
        height = Math.max(0, bounds.height - vertical * scaleY);
    }

    if (css.objectFit === 'contain' && size.width > 0 && size.height > 0 && width > 0 && height > 0) {
        const surfaceAspect = size.width / size.height;
        const boxAspect = width / height;
        if (boxAspect > surfaceAspect) {
            const fittedW = height * surfaceAspect;
            if (width - fittedW > 1) {
                left += (width - fittedW) * 0.5;
                width = fittedW;
            }
        } else if (boxAspect < surfaceAspect) {
            const fittedH = width / surfaceAspect;
            if (height - fittedH > 1) {
                top += (height - fittedH) * 0.5;
                height = fittedH;
            }
        }
    }

    return { left, top, width, height };
}
