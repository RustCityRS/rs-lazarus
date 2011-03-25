// Copied by rs-lazarus from its std/src/com/ms/win32/User32.ts into the RuneScape 2 (rev 641)
// client (built 2011-03-25), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// com.ms.win32.User32
// Microsoft J/Direct Win32 bindings; only reached on the Microsoft JVM, so every call is a no-op.
export class User32 {
    // com.ms.win32.User32.CallWindowProc(IIIII)I
    static CallWindowProc(_proc: number, _hwnd: number, _msg: number, _wParam: number, _lParam: number): number {
        return 0;
    }

    // com.ms.win32.User32.GetWindowLong(II)I
    static GetWindowLong(_hwnd: number, _index: number): number {
        return 0;
    }

    // com.ms.win32.User32.LoadCursor(II)I
    static LoadCursor(_hInstance: number, _cursorName: number): number {
        return 0;
    }

    // com.ms.win32.User32.SendMessage(IIII)I
    static SendMessage(_hwnd: number, _msg: number, _wParam: number, _lParam: number): number {
        return 0;
    }

    // com.ms.win32.User32.SetCursor(I)I
    static SetCursor(_cursor: number): number {
        return 0;
    }

    // com.ms.win32.User32.SetCursorPos(II)Z
    static SetCursorPos(_x: number, _y: number): boolean {
        return false;
    }

    // com.ms.win32.User32.SetWindowLong(III)I
    // com.ms.win32.User32.SetWindowLong(IILjava/lang/Object;)I
    static SetWindowLong(_hwnd: number, _index: number, _value: unknown): number {
        return 0;
    }
}
