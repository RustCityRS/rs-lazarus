/// Decode JVM Modified UTF-8 (MUTF-8) bytes into a Rust `String`.
///
/// Handles:
/// - Standard 1-byte ASCII (`0x01..=0x7F`)
/// - 2-byte sequences including `0xC0 0x80` -> U+0000
/// - 3-byte sequences including CESU-8 UTF-16 surrogate pairs
/// - Lossy fallback (`U+FFFD`) on invalid bytes so obfuscated strings never panic
pub fn decode_mutf8(bytes: &[u8]) -> String {
    // Fast path: pure ASCII without NUL
    if bytes.iter().all(|b| (0x01..=0x7F).contains(b)) {
        // SAFETY: Every byte is valid ASCII.
        return String::from_utf8(bytes.to_vec()).unwrap();
    }

    let mut units: Vec<u16> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        if b0 < 0x80 {
            units.push(b0 as u16);
            i += 1;
        } else if (b0 & 0xE0) == 0xC0 && i + 1 < bytes.len() {
            let b1 = bytes[i + 1];
            if (b1 & 0xC0) == 0x80 {
                let code = (((b0 & 0x1F) as u16) << 6) | ((b1 & 0x3F) as u16);
                units.push(code);
                i += 2;
            } else {
                units.push(0xFFFD);
                i += 1;
            }
        } else if (b0 & 0xF0) == 0xE0 && i + 2 < bytes.len() {
            let b1 = bytes[i + 1];
            let b2 = bytes[i + 2];
            if (b1 & 0xC0) == 0x80 && (b2 & 0xC0) == 0x80 {
                let code = (((b0 & 0x0F) as u16) << 12)
                    | (((b1 & 0x3F) as u16) << 6)
                    | ((b2 & 0x3F) as u16);
                units.push(code);
                i += 3;
            } else {
                units.push(0xFFFD);
                i += 1;
            }
        } else {
            units.push(0xFFFD);
            i += 1;
        }
    }

    from_utf16_keeping_lone_surrogates(&units)
}

/// Where a lone UTF-16 surrogate is kept: Java strings may hold one (RuneScape packs tables such
/// as Whirlpool's S-box into string constants, two bytes per char, so `0xDD17` is a plain value),
/// but a Rust `String` cannot. Each lone surrogate `0xD800..=0xDFFF` becomes the plane-16
/// private-use char `U+100000 + (unit - 0xD800)`, which no client string uses, and emitters turn
/// it back into the original unit with [`lone_surrogate_of`].
const LONE_SURROGATE_BASE: u32 = 0x10_0000;

pub fn from_utf16_keeping_lone_surrogates(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len());
    for decoded in char::decode_utf16(units.iter().copied()) {
        match decoded {
            Ok(c) => out.push(c),
            Err(e) => {
                let unit = e.unpaired_surrogate() as u32;
                out.push(
                    char::from_u32(LONE_SURROGATE_BASE + (unit - 0xD800)).unwrap_or('\u{FFFD}'),
                );
            }
        }
    }
    out
}

/// Converts a Rust string produced by [`decode_mutf8`] or [`from_utf16_keeping_lone_surrogates`]
/// back into its exact JVM UTF-16 code units, restoring each plane-16 lone-surrogate sentinel
/// (`U+100000..U+100800`) to a single `u16` in `0xD800..=0xDFFF` rather than a 2-unit pair.
pub fn encode_utf16_keeping_lone_surrogates(s: &str) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    let mut buf = [0u16; 2];
    for c in s.chars() {
        if let Some(unit) = lone_surrogate_of(c) {
            out.push(unit);
        } else {
            out.extend_from_slice(c.encode_utf16(&mut buf));
        }
    }
    out
}

/// The lone UTF-16 surrogate a char from [`decode_mutf8`] stands for, if it is one.
pub fn lone_surrogate_of(c: char) -> Option<u16> {
    let code = c as u32;
    (LONE_SURROGATE_BASE..LONE_SURROGATE_BASE + 0x800)
        .contains(&code)
        .then(|| (0xD800 + (code - LONE_SURROGATE_BASE)) as u16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_ascii_and_nul() {
        assert_eq!(decode_mutf8(b"hello"), "hello");
        assert_eq!(decode_mutf8(&[b'a', 0xC0, 0x80, b'b']), "a\0b");
    }

    #[test]
    fn keeps_lone_surrogates() {
        // 0xDD17 alone (from Whirlpool's packed S-box): ED B4 97
        let s = decode_mutf8(&[b'a', 0xED, 0xB4, 0x97, b'b']);
        let units: Vec<Option<u16>> = s.chars().map(lone_surrogate_of).collect();
        assert_eq!(units, vec![None, Some(0xDD17), None]);
    }

    #[test]
    fn decodes_cesu8_surrogate_pair() {
        // U+1F600 (😀) encoded as CESU-8 surrogates D83D DE00
        let bytes = [0xED, 0xA0, 0xBD, 0xED, 0xB8, 0x80];
        assert_eq!(decode_mutf8(&bytes), "😀");
    }
}
