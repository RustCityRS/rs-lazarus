import { expect, mock, test } from 'bun:test';
import { BufferedImage } from '../src/java/awt/image/BufferedImage';
import { MediaTracker } from '../src/java/awt/MediaTracker';
import { Toolkit } from '../src/java/awt/Toolkit';

test('AWT reports the dimensions and decode error for a four-component JPEG', async () => {
    // A 3x2 four-component JPEG without an Adobe marker, as used by the loading-screen capability check.
    const bytes = new Int8Array(Buffer.from(
        '/9j/2wBDAAYEBQYFBAYGBQYHBwYIChAKCgkJChQODwwQFxQYGBcUFhYaHSUfGhsjHBYWICwgIyYnKSopGR8tMC0oMCUoKSj/wAAUCAACAAMEQxEATREAWREASxEA/8QAFgABAQEAAAAAAAAAAAAAAAAABgQH/8QAFBABAAAAAAAAAAAAAAAAAAAAAP/aAA4EQwBNAFkASwAAPwClop+Jv//Z',
        'base64',
    ));
    const image = Toolkit.getDefaultToolkit().createImage(bytes);
    const tracker = new MediaTracker(null);
    tracker.addImage(new BufferedImage(1, 1, 2), 0);
    await tracker.waitForAll();
    expect(tracker.isErrorAny()).toBe(false);
    tracker.addImage(image, 1);
    await tracker.waitForAll();
    expect([image.getWidth(null), image.getHeight(null)]).toEqual([3, 2]);
    expect(tracker.isErrorAny()).toBe(true);
    expect(image.prepare(null)).toBe(false);
    expect(image.rgbaBytes).toBeNull();
});

test('MediaTracker.waitForAll completes when the browser rejects an image', async () => {
    const previous = Object.getOwnPropertyDescriptor(globalThis, 'createImageBitmap');
    const decode = mock(async () => { throw new Error('Invalid image'); });
    Object.defineProperty(globalThis, 'createImageBitmap', { configurable: true, value: decode });
    try {
        const image = Toolkit.getDefaultToolkit().createImage(Int8Array.of(1, 2, 3));
        const tracker = new MediaTracker(null);
        tracker.addImage(image, 0);
        await tracker.waitForAll();
        expect(decode).toHaveBeenCalledTimes(1);
        expect(tracker.isErrorAny()).toBe(true);
        expect(image.getWidth(null)).toBe(-1);
    } finally {
        if (previous) Object.defineProperty(globalThis, 'createImageBitmap', previous);
        else Reflect.deleteProperty(globalThis, 'createImageBitmap');
    }
});
