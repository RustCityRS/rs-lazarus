import { expect, mock, test } from 'bun:test';
import { Canvas } from '../src/java/awt/Canvas';
import { AffineTransform } from '../src/java/awt/geom/AffineTransform';
import { Graphics2D } from '../src/java/awt/Graphics2D';
import { Image } from '../src/java/awt/Image';
import { BufferedImage } from '../src/java/awt/image/BufferedImage';
import { PixelGrabber } from '../src/java/awt/image/PixelGrabber';
import { MediaTracker } from '../src/java/awt/MediaTracker';
import { Toolkit } from '../src/java/awt/Toolkit';
import { ByteArrayInputStream } from '../src/java/io/ByteArrayInputStream';
import { ImageIO } from '../src/javax/imageio/ImageIO';

test('Graphics2D composes rotation around an anchor with translation and restores identity', () => {
    const context = {
        canvas: {},
        drawImage: mock(),
        restore: mock(),
        save: mock(),
        transform: mock(),
    };
    const sprite = new Image();
    const surface = {} as HTMLCanvasElement;
    sprite.$drawingSurface = () => surface;
    const graphics = new Graphics2D(context as unknown as CanvasRenderingContext2D);
    graphics.rotate(Math.PI / 2, 18, 26);
    graphics.translate(14, 20);
    expect(graphics.drawImage(sprite, null, null)).toBe(true);
    // Java 8 AffineTransform maps the image origin to (24, 22) after these two calls.
    expect(context.transform.mock.calls).toEqual([[0, 1, -1, -0, 24, 22]]);
    expect(context.drawImage.mock.calls).toEqual([[surface, 0, 0]]);
    graphics.setTransform(new AffineTransform());
    expect(graphics.drawImage(sprite, null, null)).toBe(true);
    expect(context.transform).toHaveBeenCalledTimes(1);
    expect(context.restore).toHaveBeenCalledTimes(2);
    expect(sprite.getGraphics()).toBeInstanceOf(Graphics2D);
    expect(new Canvas().getGraphics()).toBeInstanceOf(Graphics2D);
});

test('PixelGrabber copies an ImageIO raster to the requested offset and row stride', () => {
    const png = 'iVBORw0KGgoAAAANSUhEUgAAAAMAAAACCAYAAACddGYaAAAAIElEQVR4nGNgYGBgEDIJa9h46PJ/RhCHlZ2bgYOL4z8ASSsFk7NXwxQAAAAASUVORK5CYII=';
    const image = ImageIO.read(new ByteArrayInputStream(new Int8Array(Buffer.from(png, 'base64'))));
    const pixels = new Int32Array(8).fill(23);
    expect(new PixelGrabber(image, 1, 0, 2, 2, pixels, 1, 4).grabPixels()).toBe(true);
    expect(Array.from(pixels, value => value >>> 0)).toEqual([
        23, 0x80123456, 0xffb1c2d3, 23, 23, 0x0005070b, 0xff0d1113, 23,
    ]);
});

test('PixelGrabber applies the opaque RGB color model to BufferedImage samples', () => {
    const image = new BufferedImage(2, 1, 1);
    image.setRGB(0, 0, 2, 1, Int32Array.of(0x00123456, 0x78010203), 0, 2);
    const pixels = new Int32Array(2);
    expect(new PixelGrabber(image, 0, 0, 2, 1, pixels, 0, 2).grabPixels()).toBe(true);
    expect(Array.from(pixels, value => value >>> 0)).toEqual([0xff123456, 0xff010203]);
});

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
