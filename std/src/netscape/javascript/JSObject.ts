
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
