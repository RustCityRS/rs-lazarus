// Copied by rs-lazarus from its std/src/jvm/utf8.ts into the Old School RuneScape (rev 127) client
// (built 2016-11-17), decompiled to TypeScript on 2026-12-09. Do not edit: regenerating the client
// overwrites this file. To fix a problem, push the change to rs-lazarus's main branch:
// https://github.com/RustCityRS/rs-lazarus

const utf8 = new TextEncoder();

// The bytes of a string token: what java.lang.String.getBytes(Ljava/nio/charset/Charset;)[B
// returns for StandardCharsets.UTF_8.
// A surrogate pair is one 4-byte sequence, and every unpaired surrogate (a high surrogate not followed by a low one,
// or a low surrogate not preceded by a high one) becomes Java's replacement byte '?' (0x3F). TextEncoder, and
// String.prototype.toWellFormed, would give U+FFFD (EF BF BD) instead. So the unpaired surrogates are replaced here,
// before encoding, and the native TextEncoder only ever sees a well-formed string. This also avoids a crash: Bun
// 1.2.14's TextEncoder panics ("Internal assertion failure", exit 134) when a string ends in an unpaired high
// surrogate that follows a non-surrogate unit, for example 'A\uD800'.
export function javaUtf8Bytes(value: string): Uint8Array {
    let wellFormed = '';
    let start = 0;
    for (let i = 0; i < value.length; i++) {
        const c = value.charCodeAt(i);
        if (c < 0xd800 || c > 0xdfff) {
            continue;
        }
        if (c < 0xdc00 && i + 1 < value.length) {
            const next = value.charCodeAt(i + 1);
            if (next >= 0xdc00 && next <= 0xdfff) {
                i++;
                continue;
            }
        }
        wellFormed += value.slice(start, i) + '?';
        start = i + 1;
    }
    return utf8.encode(start === 0 ? value : wellFormed + value.slice(start));
}
