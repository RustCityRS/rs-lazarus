// Copied by rs-lazarus from its std/src/natives/jagtheora/index.ts into the RuneScape 2 (rev 650)
// client (built 2011-05-27), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the
// client overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

// jagtheora: Jagex's JNI binding of Xiph's Ogg, Theora and Vorbis decoders, which the client plays
// its videos with (`std/csrc/jagtheora`, driven through the JNI bridge).
//
// Its exports are the natives' own JNI names (`Java_jagtheora_ogg_OggPage_isBOS`): jagtheora's
// classes keep their names in every revision, so no mapping binds them.

import { JniLibrary } from '../../jvm/jni';

export const JagtheoraLibrary = {
    /** Instantiates jagtheora so that `System.load` of `jagtheora.dll` / `libjagtheora.so` links its natives. */
    async load(url = '/wasm/jagtheora.wasm'): Promise<boolean> {
        return (await JniLibrary.load('jagtheora', url)) !== null;
    },
};
