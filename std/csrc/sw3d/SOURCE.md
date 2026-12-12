# `sw3d` Native Software Renderer (WASM Port for Revision 647)

Standalone WebAssembly port of the Jagex `sw3d` native software renderer (mode 2) for the Revision 647 browser client (`G-029`).

## Upstream Provenance

- **Repository:** <https://github.com/StrongHold/runescape-667>
- **Directory:** `natives/src/main/native/sw3d/`
- **Pinned commit:** `cb69c1deb633790a59a0468e86d34e000b75758a` (2026-11-02)
- **Original target:** Revision 667 native `libsw3d` clean-room C replacement (25 files vendored verbatim as the starting baseline).
- **Adapted target:** Revision 647 stock Windows `sw3d.dll` bit-for-bit parity, compiled to standalone WebAssembly (`src/3rdparty/sw3d/sw3d.wasm`).

## Reproducible Build Instructions

Requires **Zig 0.13.0** (used only as the C compiler, `zig cc`; the same pinned toolchain as `jagtheora`, `js5-bzip`, `js5-whirlpool` and `js5-zlib`) and Python 3. The script refuses any other Zig version. A copy of the `ziglang` 0.13.0 package lives in `out/zig-0.13`; on Windows, pass an absolute path.

```bash
python 3rdparty/sw3d/build.py --zig /path/to/zig
```

### Build Flags (`3rdparty/sw3d/build.py`)

```
zig cc -target wasm32-wasi -mexec-model=reactor -O3 -flto -std=gnu11 \
  -mnontrapping-fptoint -mbulk-memory -msimd128 -DSW3D_WASM -D_GNU_SOURCE -I 3rdparty/sw3d \
  -Wl,--strip-all -Wl,-z,stack-size=1048576 \
  -Wl,--initial-memory=0x1000000 -Wl,--max-memory=0x40000000 \
  -Wl,--export=<each Java_* and sw3d_* symbol> \
  -o src/3rdparty/sw3d/sw3d.wasm <22 C units>
```

- Zig 0.13 parses `--initial-memory` / `--max-memory` as hexadecimal, hence the `0x` (16 MiB initial, 1 GiB maximum).
- `-mnontrapping-fptoint` is part of the parity contract, not an optimisation. The float code must stay IEEE-exact, so never add `-ffast-math` or `-fno-signed-zeros`. `-msimd128` enables bit-exact WebAssembly SIMD128 vectorisation in `render.c`, `toolkit.c`, `shape.c`, and `sprite.c`.
- The build is reproducible: rebuilding gives byte-identical output.
- Until 2026-11-28 this was built with Emscripten 5.0.7 (188,584 bytes, SHA-256 `f8062b45…ba4930`). The Zig build passes the same 10 `test/sw3d-wasm.test.ts` tests and all stock-DLL comparison suites.

### Build Artifact

- **Output path:** `src/3rdparty/sw3d/sw3d.wasm`
- **Binary size:** `312,483` bytes
- **SHA-256:** `cf19260350eb5cad0694d8933dd7dcb574fc1c9ddb33660b3fc10a532979dcaf`
- **Host imports (`env`):** `2`: `sw3d_host_load_texture` and `sw3d_host_load_metrics`
- **WASI imports:** `1`: `wasi_snapshot_preview1.random_get`. It is used only by wasi-libc's stack-protector canary constructor. `Sw3dWasm.ts` returns `ENOSYS`, so wasi-libc uses its fixed fallback canary and instances stay deterministic.
- **Memory:** exported as `memory`, 256 to 16,384 pages (16 MiB to 1 GiB). The stack is the first 1 MiB (`--stack-first`). `Sw3dWasm.ts` re-creates its typed-array views on every access, so heap growth needs no callback.
- **Exports:** `217` total. `171` `Java_*` JNI entry points: all `169` live 647 `sw3d.dll` exports plus `Java_j_h` and `Java_i_J`. `44` `sw3d_*` linear-memory bridge helpers. Plus `memory` and `_initialize`, the WASI reactor entry that `Sw3dWasm.ts` calls once per instance to run the C constructors (allocator, stack guard).

## File Inventory

### Added Files (WASM Host Runtime & Build, 5 files)

- `build.py` -- Zig 0.13.0 (`zig cc`) build driver; auto-collects all `JNIEXPORT ... JNICALL Java_*` and `SW3D_EXPORT sw3d_*` symbols across the 22 compiled C units.
- `jni.h` -- Minimal C11 JNI header (`JNIEnv`, `JNINativeInterface_`, `jobject`, `jarray`, typed array/method callbacks) backed by linear-memory handles for WASM.
- `wasm_jni.c` -- Pure-C linear-memory JNI table (`WasmObject`, `WasmArray`, exception state, texture/metrics callback trampolines into `sw3d_host_load_texture` / `sw3d_host_load_metrics`, `toolkitShadowObject` allocation).
- `wasm_surface.c` -- Pure-C WASM replacement for macOS `surface.m` (`Java_p_ba`/`Java_p_w`/`Java_p_sa`/`Java_p_H`/`surfaceCreate`/`surfaceResize`/`surfacePixels`/`surfaceWidth`/`surfaceHeight`).
- `wasm_bridge.c` -- `44` `sw3d_*` linear-memory exports for TypeScript (`src/toolkit/sse/Sw3dWasm.ts`): malloc/free, object/array wrappers, raster pixel/depth/clip views, sprite/depth/matrix/surface/shadow/model vertex views, exception inspection (`sw3d_exception_flag_ptr`), batched ground tile rendering (`sw3d_draw_visible_tiles`), and allocated-memory counter.

### Unchanged Upstream 667 Files (8 files)

`README.md`, `handle.c` (replaced by `wasm_jni.c` in WASM build), `mask.c`, `pool.c`, `reciprocal-answers.h`, `shadow.c`, `surface.m` (replaced by `wasm_surface.c` in WASM build), `worker.c`.

### Modified Upstream 667 Files -- Complete 667 → 647 Changelog (17 files)

1. **`reciprocal.h`, `reciprocal.c`**
   - Replaced 667 Rosetta/ARM 11-bit reciprocal approximations with exact x86_64 12-bit `RCPPS` (`4096`-entry table) and 13-bit `RSQRTSS` (`8192`-entry table) matching stock Windows 647 `sw3d.dll`.
2. **`matrix.c`**
   - Replaced `sinf`/`cosf` table generation with the exact 647 Windows CRT/x87 trig polynomial so all `1,572,864` angle-sweep float32 bits match `sw3d.dll`.
   - Added `cvtss2si()` returning `INT32_MIN` (`0x80000000`) on NaN / out-of-range floats, and negated `(float) x` before subtraction in `setCamera` to avoid `INT32_MIN` negation overflow.
   - Aligned 4×4 `compose()` to SSE pairwise summation `(t0 + t2) + (t1 + t3)` matching `sw3d.dll`.
3. **`blend.c`**
   - Fixed `BLEND_ALPHA` to preserve `(alpha << 24)` in the top byte (matching 647) instead of forcing `0xFF`.
   - Matched `BLEND_ADD` to 647's exact saturating SWAR channel formula.
4. **`shape.c`**
   - Added `IllegalArgumentException` throws for invalid blend modes (`mode < 0 || mode > 2`).
   - Changed depth test `nearerThan` to `!(depths[...] <= depth)` so `NaN` depth buffer entries pass as in x86 `UCOMISS`.
5. **`sprite.c`**
   - Fixed `Java_j_ua` to read source ARGB pixels from index `0` (matching 647 `sw3d.dll` behaviour).
   - Rewrote `drawTextureOverRect` to 4-lane float stepping with `depth <= deep[col]` for bit-exact scaled/billboard/particle sprites.
6. **`font.c`**
   - Fixed `plotMasked` (`h.NA` / `n.PA`) clip offset (`+ raster.clipLeft` except `mono && alpha == 0xFF`).
   - Made forced-palette masked `n.PA` write opaque `(uint32_t) colour` with safe bounded glyph/mask reads (see *Documented Stock-DLL Quirks* below).
7. **`point.c`**
   - Added `sseToInt32()` (`INT32_MIN` on NaN/Inf/overflow) and IEEE-754 negated range comparisons `!(v >= lo && v <= hi)` so NaN coordinates produce exact 647 clip flags.
8. **`colour.c`**
   - Aligned `channel()` and `sunlitColour()` float operation order and `magnitude == 0` guard to 647 `sw3d.dll`.
9. **`toolkit.c`**
   - Changed `projectionMiddled(width, height)` to integer-halved `width >> 1` / `height >> 1` and called `projectionMiddled` in `Java_oa_t` when rebinding a canvas surface (preserving target-switch parity with 647).
10. **`ground.c`**
    - Encoded `waterAlpha << 24` in `tile->colour` and `0xFF000000u` on uniform `!disableable` / overlaid `tile->plan` corners; aligned `cornerUnder()` to `* (1.0f / 255.0f)`.
    - Added 647 ground point-lighting (`Java_t_V`, `TileLightSlot`, `groundLightVertex`) and diagonal tile splitting (`buildSplitTile` with 647's hardcoded `128.0f` plane equation, `groundTileForDraw`, `groundTileCornerFloat`, `groundTileLocalUV`) while keeping original tiles intact for minimap (`Java_a_ta`) and tile shadows (`Java_t_fa`).
    - Skipped hollow faces (`groundTileFaceHollow`) in `castTileShadow` and returned an empty `side × side` shadow from `Java_t_fa` when all faces of a tile are hollow.
11. **`model.c`**
    - Removed erroneous double-free of `model->billboards` / `model->faceBillboard` in `unlight()`.
    - Normalized vertex normals by `1.0f / magnitude` in `calculateNormals` with `(nz*nz + ny*ny) + nx*nx` accumulation order.
    - Ran `takeTextures()` before `placeOnTexture()`, handled `metrics->skipFaces` (`HIDDEN_AT_A_JOIN`), and filtered hidden/untextured faces in `boxesOfSpaces()`.
    - Aligned `turnOfSpace`, `placeAroundAxis` (added cylindrical UV seam wrapping), `placeByNearestAxis` (cube mapping), `placeRoundPoint`, and 3-vertex UV dot order to 647 `sw3d.dll`.
    - Upgraded `Billboard` with `label`, unlit HSL+alpha `colour`, `scaleX`/`scaleY`/`offsetX`/`offsetY`/`angle`, vertex centroid collapse in `readBillboards`, billboard duplication in `Java_i_ZA`, and `step 8/9/10` animation support in `Java_i_P`.
    - Tracked `model->mirrored` across `Java_i_v` and `Java_i_ZA` so mirrored models swap UV corners 1 and 2 to match swapped `faceB`/`faceC`.
    - Fixed `Java_a_r` (`merge`) `sharedNormalsOf` to seed `mine[vertex] = here` and `theirs[other] = there` before accumulating and preserve existing normals.
    - Fixed `Java_i_p` `onTheGround` (`< size`, not `< size - 1`) and `reachCeiling` (`mode 5` does not subtract `gap`).
12. **`render.c`**
    - Fixed `lineOffScreen` (`oa.JA` / `oa.r`) to use live clip bounds, `hasZoom`, independent bit checks, and NaN-safe comparisons.
    - Aligned `fillSpan` 4-lane start to `(from + raster.clipLeft) & 3`, wrote depth on ground even when translucent (`drawingTile || ((faceShows == WHOLLY_SOLID || texels != NULL) && !texelsBlend)`), and added all 4 `water` channels.
    - Updated `narrow()` and `hold()` to match x86 `CVTTSS2SI` + `PACKSSDW` overflow clamping (`-32768` / `0`), and changed `side.water[part]` in `sideBetween()` to use `narrow()`.
    - Matched `laidOver` to 647's exact `155/100` translucent water ground SWAR blend and 4-channel `(colour[part] >> 8)` model alpha blend.
    - Preserved `(colour >> 24)` in `cornerAt` (`(255 - faceAlpha)` on models, `waterAlpha`/plan alpha on tiles) and aligned `groundCornerAt` float distribution.
    - Fixed `Java_a_ta` (minimap): `step = size >> 8; if (!step) return;`, `drawingTile = 1`, and removed spurious `- clipLeft / - clipTop` in `planCorner`.
    - Disabled translucent water blend in `layTextureOnTile` while `underwater()->under` is active and removed `underwaterTileDrawn()` call that clobbered subsequent underwater model fog colour.
    - Fixed `pickingCylinder` (`+ centreX / + centreY`, receives `smaller`), `wholeModelIsOut` (live clip bounds), `onAnyFace` (skips `HIDDEN_AT_A_JOIN`, uses `fminf`/`fmaxf`), `flatMatrix` (`scale * (1.0f / zoom)`), and mirrored UV corner lookup in `renderModel`.
    - Moved `drawBillboard` after face passes using modelview projection, `board.colour`, `scaleX/Y`, `offsetX/Y`, `hw <= 0 || hh <= 0`, without skipping `disableable`.
    - Fixed `Java_a_O` particles: clip-relative `(across, down)`, `pw > 0` guard, `point[3] > 0.0f` guard before `roughReciprocal`, and `wide + 1`.
    - Hardened `fillSpan`, `fillTriangle`, `drawBillboard`, `renderModel`, `onAnyFace`, and `Java_a_e` against null buffers, NaN/Inf coordinates, and out-of-range vertex/output indices.
13. **`sw3d.h`**
    - Declared `modelMirrored`, `modelBillboardFull`, `groundTileForDraw`, `groundTileCornerFloat`, and `groundTileLocalUV` for cross-unit calls.
14. **`texture.c`, `offscreen.c`, `depth.c` + Batch 15C WASM Memory & Safety Hardening (`build.py`, `model.c`, `toolkit.c`, `wasm_surface.c`, `point.c`, `shape.c`, `ground.c`, `sprite.c`, `render.c`)**
    - Enabled `-mnontrapping-fptoint` and raised the maximum memory to 1 GB in `build.py` (then Emscripten `-sMAXIMUM_MEMORY=1073741824`, now Zig `-Wl,--max-memory=0x40000000`).
    - Added 16-byte-aligned reference-counted `SharedBuf` sharing + copy-on-write mutators (`sbufEnsureUnique`), atomic self-copy + OOM `IllegalStateException`, `& 0xfffff` function-mask checks, `safeDiv` / `asinf` / `sqrtf` clamping, and vertex/face bounds guards across `model.c`.
    - Changed `texture.c` `UNHELD` from `0xff` to `0xffff` (fixing collision with texture ID `255`), bounded `walkLater`, and validated `slotFor` + pixel array lengths before eviction.
    - Added full source/dest rectangle clipping in `offscreen.c:blit()`, `int64_t` overflow/zero-dim guards in `toolkit.c`/`wasm_surface.c`/`depth.c`/`shape.c`/`point.c`/`sprite.c`, `shadowDownShift = 3` default in `toolkit.c`, and per-ground `shadowShift`/`shadowAcross` snapshotting in `ground.c`.
15. **G-046 Bit-Exact WASM SIMD128 & Batching Optimizations (`build.py`, `sw3d.h`, `render.c`, `reciprocal.h`, `reciprocal.c`, `toolkit.c`, `ground.c`, `model.c`, `texture.c`, `shape.c`, `sprite.c`, `wasm_jni.c`, `wasm_bridge.c`)**
    - Enabled `-msimd128` in `build.py` (keeping IEEE-exact floats and `-mnontrapping-fptoint`), compiled diagnostic `getenv`/trace/tally helpers to compile-time constants/no-ops under `#ifdef SW3D_WASM`, and packed `RECIPROCAL_MANTISSAS_4096` as `uint16_t` (`<< 11`, halving LUT cache footprint).
    - Specialized `fillTriangle`/`fillHalfK` into `noinline` per-kernel SIMD128 half-triangle loops (opaque/water Gouraud, opaque/shadowed/cutout/alpha/water-tile single-textured, and 4-pixel SIMD 3-way blended ground with shared-UV/shared-texel skip), with unified masked SIMD quads, SIMD 4×4 `d/u/v/w` transpose, SIMD edge stepping, and zero-copy `Corner *` passing.
    - Eliminated per-draw heap allocations (`combined` stack `Transform`, stack `shadeBuf`/`underBuf`, stack `landedBuf`, zero-copy particle `GetPrimitiveArrayCritical`), added fast-path single-pass/bucketed face dispatch in `renderModel`, early tail return in `texture.c:wantedNow`, SIMD `depthClear` and horizontal fills, and hoisted `(op, mode)` loops in `sprite.c`.
    - Added `sw3d_draw_visible_tiles` (1 WASM call per ground plane with hoisted projection transform) and `sw3d_exception_flag_ptr` (zero-crossing exception flag check in `Sw3dWasm.ts`).
    - Wave 2 (`render.c`): added `RECIP_INT_1025[1025]` and pre-shifted `RECIP_MANT_SHL11[4096]` constructor tables, positive-normal single-compare `approximateReciprocal4`, register-only `spanSetupVec`/`buildQuad16FromVec` with `skipped == 0` fast path, 1-register packed `vStep4` (`buildSpanDUVWPacked`), factored `fillHalfTexSlowUV` + unmasked interior quad loops + 1-pixel early-Z fast path + early-Z head/tail scalar split, exact 16-bit split `mul8x16hi16`/`mul8x16hi8` in `shadeTex4`/`applyShadow4`/`fillHalfBlendedImpl` (cutting `u32x4.extmul` calls), lazy `acrossBottom` and pointer steps in `fillTriangle`, `FogCache` + per-vertex `Projected.fogFade` + SIMD `cornerAtFast`/`groundCornerAtFast`, and `ModelTexCache` + early vertical/0-height reject + hoisted `litByNearbyFast` in `renderModel`.
16. **rs-lazarus: copy only what is read (`toolkit.c`, `render.c`)**
    - rs-lazarus's JNI (`std/csrc/jni/jni_host.c`) cannot pin a Java array, so `GetPrimitiveArrayCritical` and `Get<Type>ArrayElements` copy the whole array. The client passes its shared scratch arrays (24573 ints) to `Toolkit.setLights` for every entity drawn and to `Worker.drawParticles`, so both now copy just the elements they read: `setLights` the kept lights' five ints and one float each into stack arrays, `drawParticles` the first `count` of each array into buffers kept between draws (the `zero-copy` critical path of item 15 copied all four whole arrays per draw here). In the WasmGC build each whole-array copy also crossed out of the client's module and back, which made software mode slower than safe mode.

## Documented Stock-DLL Quirks (`G-029`)

Across all **18** stock 647 `sw3d.dll` comparison suites (`test/647/sw3d-wasm.test.ts`), `sw3d.wasm` achieves **100% bit-exact parity** on every defined case. Only two stock Windows 647 `sw3d.dll` quirks intentionally differ:

1. **`Java_j_h` (`28-frame-capture-{false,true}`):** Stock Windows 647 `sw3d.dll` did not export `Java_j_h`, causing `UnsatisfiedLinkError` in the Windows capture harness. `sw3d.wasm` implements `Java_j_h` cleanly and captures the framebuffer region without throwing.
2. **Forced-palette masked `n.PA` (`23-glyph-mask-ramp`, `24-glyph-{0,1,2}-false-true-true`):** Stock 647 `sw3d.dll` performs unchecked out-of-bounds memory reads on 97 pixels in those 4 glyph-mask stress frames (undefined behaviour documented in `glyphs-bounded.json`). `sw3d.wasm` renders safely within glyph/mask bounds without OOB memory access.

## rs-lazarus Changes

This copy comes from client-ts (branch `647`) and is built by `lazarus-ts`'s `vendor.rs`, not `build.py`. It runs under the generic JNI bridge (`std/csrc/jni/jni_host.c`, `std/src/jvm/jni.ts`), so client-ts's `wasm_jni.c`, `wasm_surface.c` and `wasm_bridge.c` are left out:

- No export or callback is named after a client revision. Each export is `Java_sw3d_<Class>_<name>`, as though `sw3d.<Class>` declared `native <name>` (`Java_i_v` above is `Java_sw3d_Model_mirror`). The client methods sw3d calls back are looked up as `askForTexture(S)Z`, `askForMetrics(S)Z` and `buildShadow()Ljava/lang/Object;`, which were 647's `WA`, `c` and `OA`. The `jni` rows of each revision's mapping (`clients/<revision>/mapping.tsv`) tie its natives and callbacks to these names, so `clients/647/mapping.tsv` also translates the 647 names used above. The 667 sources named 647's `i.B(JIZ)V` `Java_i_J`, so the old `aliases.c` shim between the two is gone. lazarus-ts vendors sw3d only for a client whose mapping binds natives to it, and writes the bindings into the generated `$jni.ts` (`bindJniLibrary`).
- `surface_host.c` presents through the `lazarus_sw3d.present` import, and `sw3d_wasm.h` is force-included to compile away the diagnostic `getenv`/stdio calls.
- `texture.c` `slotFor` moves the slot it hands out to the end of the LRU order (`wantedNow`). The bridge cannot run the client's async texture answer inside the renderer's ask, so uploads arrive later and several at once. Without this, each upload took the slot the one before it had just been given, and the client regenerated every texture but the last on every frame. For a synchronous upload this changes nothing, because the renderer moves the slot straight after.
