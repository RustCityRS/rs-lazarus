// Copied by rs-lazarus from its std/src/netscape/javascript/JSObject.ts into the Old School
// RuneScape (rev 114) client (built 2016-05-05), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus


// netscape.javascript.JSObject
export class JSObject {
    // netscape.javascript.JSObject.getWindow(Ljava/applet/Applet;)Lnetscape/javascript/JSObject;
    static getWindow(_applet: unknown): JSObject {
        return new JSObject();
    }

    // netscape.javascript.JSObject.eval(Ljava/lang/String;)Ljava/lang/Object;
    eval(_script: string | null): unknown {
        return null;
    }

    // netscape.javascript.JSObject.call(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/Object;
    call(_methodName: string | null, _args: Array<unknown> | null): unknown {
        return null;
    }
}
