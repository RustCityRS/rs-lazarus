# tinymidipcm

[tinymidipcm.c](tinymidipcm.c) adapts the MIDI rendering loop from Zorian Medwid's
[tinymidipcm](https://github.com/misterhat/tinymidipcm/blob/8b639036e6facaca5e482c8dd7713c5d9c974dbb/tinymidipcm.c).
Lazarus builds it with `zig cc` as `tinymidipcm.wasm`. The bridge handles partial render blocks
and exposes memory allocation and an optional embedded SoundFont to
[`TinyMidiWasm`](../../src/natives/midi.ts), which plays the stereo PCM through Web Audio.

## Sources and licenses

- **tinymidipcm** (MIT). The [upstream package](https://github.com/misterhat/tinymidipcm/blob/8b639036e6facaca5e482c8dd7713c5d9c974dbb/package.json)
  names Zorian Medwid as the author. The copyright placeholders in
  [`COPYING`](https://github.com/misterhat/tinymidipcm/blob/8b639036e6facaca5e482c8dd7713c5d9c974dbb/COPYING)
  appear here as published.
- **[TinySoundFont](tsf.h) v0.9** (MIT) by Bernhard Schelling, based on Steve Folta's SFZero.
  This copy changes the file callbacks and adds Android SDL support. The Wasm build disables file I/O.
- **[TinyMidiLoader](tml.h) v0.7** (zlib) by Bernhard Schelling. This copy changes the memory
  read callback and skips a RIFF wrapper before the MIDI header.

Both headers come from [TinySoundFont](https://github.com/schellingb/TinySoundFont) and retain
their original notices. For clients that use the synth, Lazarus includes the [MIDI notices](LICENSE.md)
in the generated project's `LICENSE.md` and in `dist/client.js`.

## SoundFont

`--soundfont` embeds an Opus-encoded SoundFont in the module. Without one, the browser tries
to fetch `SCC1_Florestan.sf2`. The [included SoundFont](SCC1_Florestan.sf2) is a separate asset.
Its metadata names it “Florestan Basic GM GS” and lists “Public Domain” in the `ICOP` field.
