# image-decode

`image-decode.wasm`: PNG and JPEG decoding for `javax.imageio.ImageIO.read` and
`java.awt.Toolkit.createImage` (`std/src/natives/image.ts`). It is synchronous, so the decompiled
callers stay synchronous too. An awaited decode made every 742 texture, sprite, font and model draw
`async`. `crates/lazarus-ts/src/vendor.rs` (`build_image_decode`) builds it for every client that
reaches `natives/image.ts`, and the client's boot loads it before the client starts.

- `decoder.c`: the module's exports, a bump allocator, and the PNG decoder. The PNG decoder follows
  `std/src/javax/imageio/png.ts` rule for rule and uses zlib from `../js5-inflate/zlib`. For
  libjpeg, `decoder.c` supplies an error manager that traps instead of printing and exiting
  (`jerror.c`'s), and a memory source (instead of `jdatasrc.c`'s `FILE` source).
- `jconfig.h`: libjpeg's configuration for wasm32, written from `jconfig.doc`.
- `jpeg-6b/`: the Independent JPEG Group's libjpeg 6b. Java's JPEG readers are built on this
  library. Only the decompression sources and their headers are included, with the IJG `README`.

## Source

`jpeg-6b/` holds files from `jpegsrc.v6b.tar.gz` (https://www.ijg.org/files/jpegsrc.v6b.tar.gz,
SHA-256 `75c3ec241e9996504fe02a9ed4d12f16b74ade713972f3db9e65ce95cd27e35d`), copied unmodified:
`README`, `jpeglib.h`, `jpegint.h`, `jerror.h`, `jmorecfg.h`, `jinclude.h`, `jdct.h`, `jdhuff.h`,
`jmemsys.h`, `jversion.h`, and the decompressor's sources listed in `LIBJPEG_DECODER` in
`vendor.rs`. Additions are `../jconfig.h` and `../decoder.c`; no IJG file is changed.

This software is based in part on the work of the Independent JPEG Group.

## Checking

The JPEG output matches libjpeg-turbo's (Pillow, `JDCT_ISLOW`, fancy upsampling) pixel for pixel on
baseline and progressive files, grayscale and 4:4:4, 4:2:2 and 4:2:0, with and without restart
intervals. It also matches `std/src/java/awt/jpeg.ts`, the TypeScript fallback the runtime uses
until the module loads. The PNG output matches `png.ts` on every color type and bit depth, palettes
with `tRNS`, color-key transparency and Adam7.
