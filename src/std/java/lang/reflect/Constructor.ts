// Copied by rs-lazarus from its std/src/java/lang/reflect/Constructor.ts into the Old School
// RuneScape (rev 110) client (built 2016-03-24), decompiled to TypeScript on 2026-12-09. Do not
// edit: regenerating the client overwrites this file. To fix a problem, push the change to
// rs-lazarus's main branch: https://github.com/RustCityRS/rs-lazarus

import { AccessibleObject } from './AccessibleObject';
import { unboxReflectArg } from './unbox';

/** Builds an instance from the constructor's arguments, already unboxed. */
export type ConstructorFactory = (args: unknown[]) => unknown;

// java.lang.reflect.Constructor
// Backed by a factory the decompiler emitted: a class's registered zero-argument factory, or a
// constructor published with its class description (Class.describe).
export class Constructor extends AccessibleObject {
    private readonly factory: ConstructorFactory;

    // Creates a java.lang.reflect.Constructor from generated reflection metadata.
    constructor(factory: ConstructorFactory) {
        super();
        this.factory = factory;
    }

    // java.lang.reflect.Constructor.newInstance([Ljava/lang/Object;)Ljava/lang/Object;
    newInstance(initargs: Array<unknown> | null): unknown {
        return this.factory((initargs ?? []).map(unboxReflectArg));
    }
}
