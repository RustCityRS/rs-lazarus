import { expect, test } from 'bun:test';
import { Component } from '../src/java/awt/Component';
import { Event } from '../src/java/awt/Event';
import { IndexColorModel } from '../src/java/awt/image/IndexColorModel';
import { MemoryImageSource } from '../src/java/awt/image/MemoryImageSource';
import type { ColorModel } from '../src/java/awt/image/ColorModel';
import type { ImageConsumer } from '../src/java/awt/image/ImageConsumer';
import { MouseInputKind } from '../src/web/touch-surface';
import { AwtInputType, KeyInputKind } from '../src/web/page-input';

/** A RuneScape Classic style applet: it overrides the Java 1.0 handlers and adds no listeners. */
class ClassicShell extends Component {
    readonly seen: string[] = [];

    override mouseDown(evt: Event | null, x: number, y: number): boolean {
        this.seen.push(`down ${x},${y} meta=${evt!.metaDown()} clicks=${evt!.clickCount}`);
        return true;
    }

    override mouseDrag(_evt: Event | null, x: number, y: number): boolean {
        this.seen.push(`drag ${x},${y}`);
        return true;
    }

    override keyDown(evt: Event | null, key: number): boolean {
        this.seen.push(`key ${evt!.id} ${key}`);
        return true;
    }

    override keyUp(evt: Event | null, key: number): boolean {
        this.seen.push(`release ${evt!.id} ${key}`);
        return true;
    }
}

test('a component without listeners takes Java 1.0 events through handleEvent', () => {
    const shell = new ClassicShell();
    shell.$input({ k: AwtInputType.Mouse, kind: MouseInputKind.Pressed, x: 12, y: 30, button: 3, modifiers: 4 });
    shell.$input({ k: AwtInputType.Mouse, kind: MouseInputKind.Dragged, x: 14, y: 31, button: 0, modifiers: 4 });
    // A printable key carries its character, an arrow its action key, and Shift has no 1.0 event.
    shell.$input({ k: AwtInputType.Key, kind: KeyInputKind.Pressed, keyCode: 65, keyChar: 97, modifiers: 0 });
    shell.$input({ k: AwtInputType.Key, kind: KeyInputKind.Typed, keyCode: 0, keyChar: 97, modifiers: 0 });
    shell.$input({ k: AwtInputType.Key, kind: KeyInputKind.Pressed, keyCode: 37, keyChar: 0xffff, modifiers: 0 });
    shell.$input({ k: AwtInputType.Key, kind: KeyInputKind.Released, keyCode: 37, keyChar: 0xffff, modifiers: 0 });
    shell.$input({ k: AwtInputType.Key, kind: KeyInputKind.Pressed, keyCode: 16, keyChar: 0xffff, modifiers: 1 });
    expect(shell.seen).toEqual([
        'down 12,30 meta=true clicks=1',
        'drag 14,31',
        `key ${Event.KEY_PRESS} 97`,
        `key ${Event.KEY_ACTION} ${Event.LEFT}`,
        `release ${Event.KEY_ACTION_RELEASE} ${Event.LEFT}`,
    ]);
});

test('adding a 1.1 listener stops Java 1.0 delivery, as AWT does', () => {
    const shell = new ClassicShell();
    const pressed: number[] = [];
    shell.addMouseListener({
        mousePressed: e => pressed.push(e!.getX()),
        mouseReleased() {}, mouseClicked() {}, mouseEntered() {}, mouseExited() {},
    });
    shell.$input({ k: AwtInputType.Mouse, kind: MouseInputKind.Pressed, x: 5, y: 6, button: 1, modifiers: 0 });
    expect(pressed).toEqual([5]);
    expect(shell.seen).toEqual([]);
});

test('MemoryImageSource sends palette pixels through an IndexColorModel as RGB', () => {
    const model = new IndexColorModel(8, 2, Int8Array.of(0, -1), Int8Array.of(0, 0x40), Int8Array.of(0, 0x10));
    const source = new MemoryImageSource(2, 1, model, Int8Array.of(1, 0), 0, 2);
    let rgb: number[] = [];
    let status = -1;
    const consumer: ImageConsumer = {
        setDimensions() {},
        setProperties() {},
        setColorModel() {},
        setHints() {},
        setPixels(_x, _y, _w, _h, _model: ColorModel | null, pixels) {
            rgb = Array.from(pixels!, p => p >>> 0);
        },
        imageComplete(s) {
            status = s;
        },
    };
    source.startProduction(consumer);
    expect(rgb).toEqual([0xffff4010, 0xff000000]);
    expect(status).toBe(3);
    expect(source.isConsumer(consumer)).toBe(false);
});
