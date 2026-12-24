# rs-lazarus

Decompiles and Deobfuscates RuneScape client JARs into strict TypeScript projects that run in the browser, compiled to WebAssembly (WasmGC).

<img width="1393" height="977" alt="image" src="https://github.com/user-attachments/assets/86d09ab8-51e6-4c41-ada2-b60bd1990b9a" />

## What it does

- Reads the client JAR, plus an optional loader JAR whose shared classes replace stub versions in the main one, and parses every class file.
- Inlines `jsr`/`ret` subroutines and gives each separately named local variable its own slot.
- Lifts stack bytecode into a typed IR, telling `boolean`, `byte`, `short`, `char` and `int` apart from how values are used.
- Removes obfuscation:
  - Jagex's `catch (RuntimeException)` error-reporting wrappers
  - ZKM flow flags and opaque predicates, including those that check dummy parameters
  - unused dummy parameters and write-only fields
  - methods nothing calls: later clients' obfuscator keeps the original of most methods beside the copy it gives a dummy parameter (more than half of 742's methods). Natives, JNI callbacks, reflection targets and JDK overrides stay.
  - XOR/NOT-obfuscated integer arithmetic and bitwise-operator wrapper methods
  - encoded string literals
- Moves statics that the obfuscator scattered into unrelated classes back to the class they belong to.
- Follows the applet's `destroy()` callback and inlines groups of single-use static helpers that only clear references. Shutdown keeps the original field writes in order, and helpers exposed through reflection or JNI keep their declarations.
- Lets the client run on whatever host serves it: the check of the page's host against Jagex's domains and test addresses, which the clients from 2004 to RuneScape 3 make before they start, accepts any host. No host is named in its place.
- Simplifies the IR: folds constant branches, merges blocks, collapses `StringBuffer` chains into string concatenation, folds array initializers and post-increments, and removes the temporaries the lifter introduced.
- Rebuilds control flow as `if`/`while`/`for`/`switch`/`try` with labeled `break`/`continue`, falling back to a `$pc` switch loop only for irreducible regions.
- Applies the mapping file (packages, classes, fields, methods, parameters, locals) and carries names across override groups. Packaged JVM classes keep their original paths and member names. Unmapped obfuscated names get Fernflower-style defaults (`class_1`, `method_1`, `var1`, `arg0`).
- Makes a method `async` only if it can actually block (sleep, I/O, wait), following calls and overrides.
- Orders static initialization: `static {}` blocks where import order allows, a lazy `$clinit()` elsewhere, and static and instance initializers moved to their declarations where that is safe.
- Folds overloaded constructors into one constructor with default or optional parameters, and drops unused trailing parameters.
- Infers non-null types and `readonly` fields, and leaves out default values for fields that every constructor assigns.
- Detects generic containers (linked lists, hash tables, caches), gives them type parameters and removes the casts where they are used.
- Uses `number` instead of `bigint` for `long` math whose result fits in 32 bits.
- Optimizes hot code: removes array bounds checks that can never fail, reads loop-invariant fields once before the loop and keeps array elements in locals inside loops.
- Emits strict TypeScript:
  - exact `int`/`long` semantics (`| 0`, `Math.imul`, `BigInt.asIntN`)
  - typed array-access helpers
  - separate `import type` and value imports
  - locals declared at first use, with defaults only where needed
  - no-op statements and unused locals removed
  - class members in a fixed order: statics first, then fields, the constructor and methods, each sorted by access, with `readonly` fields before mutable ones
- Swaps JDK and native classes (`java.*`, `jaggl`, `jagdx`, `jaclib`, `jagtheora`, ...) for the TypeScript runtime and copies in only the runtime modules the client uses.
- Compiles the C WASM kernels the client needs with `zig cc` (software and hardware 3D, bzip2, inflate, Whirlpool, Theora, MIDI synth), optionally with an Opus-encoded SoundFont baked in.
- Compiles the TypeScript to a WasmGC module, optimized with Binaryen's `wasm-opt`, so a hand edit of the TypeScript reaches it. `--typescript` runs the TypeScript as it is instead.
- Writes the boot code, reflection and JNI tables, `tsconfig.json`, `package.json` and `client.html`, bundles and minifies the client into `dist/client.js`, and deletes stale files left by earlier runs.

## Usage

### Requirements

- Rust 1.95 or newer (the workspace uses edition 2024)
- [Bun](https://bun.sh), on `PATH` or named by the `BUN` environment variable, to compile and bundle the client
- [zig](https://ziglang.org), to compile the WASM kernels. It is found through `--zig`, the `ZIG` environment variable, `PATH`, or the Python `ziglang` package.
- the runtime's packages, installed with `bun install` in `std/`
- `ffmpeg`, only when using `--soundfont`

### Browser compatibility

| Browser | JS / Wasm engine | WasmGC client (default)                                                                      | TypeScript client (optional) |
|---------|------------------|----------------------------------------------------------------------------------------------|------------------------------|
| Chrome  | V8               | [137](https://developer.chrome.com/release-notes/137)                                        | 103                          |
| Firefox | SpiderMonkey     | [153](https://developer.mozilla.org/en-US/docs/Mozilla/Firefox/Releases/153)                 | 113                          |
| Safari  | JavaScriptCore   | [27](https://developer.apple.com/documentation/safari-release-notes/safari-27-release-notes) | 16.4                         |

The default WasmGC build uses garbage collection, exception handling (`exnref`) and JavaScript Promise Integration (JSPI). For Chromium-based browsers such as desktop Edge or Brave, use the Chromium version they embed. On iOS, browsers built on WebKit follow the Safari row.

With `--typescript`, the game logic runs as JavaScript and native routines still run as WebAssembly. The TypeScript column gives the first versions that can unpack bundled native modules with `DecompressionStream('deflate-raw')`. The oldest versions that run a complete TypeScript client have yet to be verified. [MDN browser compatibility data](https://developer.mozilla.org/en-US/docs/Web/API/DecompressionStream/DecompressionStream#browser_compatibility)

For either build, OpenGL and DirectX modes require a WebGPU adapter and a secure context.
### Build

```sh
cargo build --release
```

This builds the decompiler (`target/release/lazarus`) and the native WasmGC compiler (`target/release/lazarus-wasm`). When using `cargo run` from the workspace root, select the binary with `--bin lazarus` or `--bin lazarus-wasm`.

To rebuild the compiler bundled with clients, run the following commands from the workspace root.

```sh
rustup target add wasm32-unknown-unknown
bun std/tools/wasm/build-compiler.ts
```

### Decompile a client

```sh
lazarus decompile path/to/client.jar -o out/client
```

This writes `dist/`, including `jav_config.ws`. If a launcher config sits beside the JAR, Lazarus copies it verbatim. Use `--jav-config path/to/jav_config.ws` when it lives elsewhere. This preserves the site's values, including parameters the client looks up by a name calculated at runtime.

With just a JAR, Lazarus finds fixed names passed to `Applet.getParameter` and supplies starter values for familiar settings. Other detected names appear as commented `# param=name=` lines. Set your world's values in the generated config before bundling.

For a client included in this repository, run the command in its revision README from that folder. It uses the local JAR and mapping and writes to the matching folder under `out/`, such as `out/rs2/225/` or `out/rs2/beta/186/`. The 530 HD command also includes the loader overlay. [Client folders](clients/) · [530 build command](clients/rs2/530/README.md)

| Option                   | Meaning                                                                                      |
|--------------------------|----------------------------------------------------------------------------------------------|
| `-o, --out <dir>`        | where to write the TypeScript project (required)                                             |
| `-m, --mapping <file>`   | mapping file (`.tsv`) with JVM names, build settings and optional CS2 opcode mappings        |
| `--jav-config <file>`    | original launcher config to copy (default: `jav_config.ws` beside the input JAR, if present) |
| `--rev <label>`          | revision label used in provenance comments, e.g. `647`                                       |
| `--overlay <jar>`        | loader JAR whose matching classes replace stub versions in the main JAR                      |
| `--zig <path>`           | the `zig` compiler for the WASM kernels                                                      |
| `--std-path <path>`      | path from the output directory to `std/` (default `../../std`)                               |
| `--no-unscatter`         | leave scattered statics where the obfuscator put them                                        |
| `--typescript`           | bundle the TypeScript as it is instead of compiling it to WasmGC                             |
| `--java-types`           | with `--typescript`: keep Java's primitive types, so it can be compiled to WasmGC later      |
| `--soundfont <file.sf2>` | SoundFont to Opus-encode and bake into the MIDI synth                                        |
| `--ffmpeg <path>`        | the `ffmpeg` used to encode `--soundfont`                                                    |
| `--built <YYYY-MM-DD>`   | when the client was built, for its notices (default: the jar's newest entry)                 |
| `--cache-url <url>`      | URL to the client's associated cache, linked in the generated README (default: `cache.txt` beside the input JAR, if present) |

The output directory holds `src/` (the client and the runtime modules it uses), `wasm/`, `dist/client.js`, `dist/jav_config.ws`, `tools/` (the WasmGC compiler and the bundler, so `bun install && bun run build` rebuilds `dist/` there, and `bun run build:ts` builds it from the TypeScript as it is), `client.html`, `README.md`, `tsconfig.json` and `package.json`. The client reads the `jav_config.ws` served next to the page. The page's query string can override its values. Each output's README lists the parameters. To type-check it with the runtime's TypeScript, after installing its own packages (`@webgpu/types` for a client with the GPU driver):

```sh
(cd out/rs2/647 && bun install)
node std/node_modules/typescript/bin/tsc --noEmit -p out/rs2/647
```

In the browser console, `window.lazarusRenderWorker` shows the active OpenGL or DirectX worker and its completed frame count. It reads `off` when the client draws without a dedicated render worker.

### Relink clientscript opcodes

If a compatible cache numbers its CS2 commands differently, add `cs2` rows to the client's `mapping.tsv`. Lazarus applies them when it decompiles the JAR, before generating TypeScript or WebAssembly. A mapping without these rows keeps the original lookup.

| kind | class | member | desc | slot | start | name | comment |
| --- | --- | --- | --- | ---: | --- | ---: | --- |
| cs2 | wc | n | `(I)[Lrc;` | 316 | | 255 | return |

This row comes from the [858 mapping for OpenRS2 #1240](clients/rs3/858/). The original JVM class, method and descriptor identify the method that returns the opcode array. The original array index goes in `slot`, the target cache ID goes in `name` and `start` stays empty. The optional comment labels the instruction. In this example the decoder looks up cache ID 255 and the interpreter still executes command 316.

Supply all rows needed to avoid collisions. Unlisted commands retain their original indices. Lazarus checks for duplicate IDs, missing source entries and out-of-bounds destinations. It supports methods that directly return an array initialized with static command fields at constant indices. The cache must have compatible command semantics and operand formats.

### Add a revision

Create `clients/<game>/<revision>/` and put the game JAR there as `client.jar`. The game is `rs1` for RuneScape Classic, `rs2` for RuneScape 2, `osrs` for Old School RuneScape and `rs3` for RuneScape 3. A beta client goes in its game's `beta` folder: `clients/rs2/beta/<revision>/`, and likewise `clients/osrs/beta/` and `clients/rs3/beta/`. Include `loader.jar` if the client needs a loader overlay, `jav_config.ws` if you have its launcher settings, and `cache.txt` with a download URL for its cache if you want the generated README to link to it. Place the revision's mapping beside the JAR as `mapping.tsv`, or generate one from the new folder with `init-mapping`.

```sh
../../../target/release/lazarus init-mapping client.jar -o mapping.tsv
```

RuneScape 2 revisions 673 to 713 are skipped. They use Cluster Flutterer, an obfuscator that packs objects into `Object[]` arrays and shared classes. The decompiled code keeps thousands of encoded multipliers, which makes it hard to read, and every field access needs an extra array load and cast, which makes it slow. Jagex added this obfuscation in [Bot-Nuking Day](https://runescape.wiki/w/Update:Bot-Nuking_Day:_Making_RuneScape_Fairer_and_More_Fun!) (October 2011, revision 669) and removed it in the [Performance Improvement Update](https://runescape.wiki/w/Update:Performance_Improvement_Update) (May 2012, revision 714) because it hurt frame rate. Revisions 669 to 672 decompile cleanly and are kept.

### Other commands

```sh
# Report bytecode features and the JDK/native APIs that JARs use (--json for machine-readable
# output, --show-apis for the full list of referenced external methods and fields)
lazarus audit path/to/client.jar [more.jar ...]

# Show which scattered statics would move and where, without decompiling
# (--overlay and -m as for decompile; --verbose lists individual moves, up to --limit, default 40)
lazarus analyze-statics clients/rs2/647/client.jar -m clients/rs2/647/mapping.tsv --verbose
```

## Client sources

Client JARs in `clients/` are sourced from:

- [OpenRS2 Archive](https://archive.openrs2.org/)
- [runetech/osrs-gamepacks](https://github.com/runetech/osrs-gamepacks)

## Login RSA key

RuneScape 2 clients from revision 186 to 597 (2003 to 2009) encrypt the login block with the same RSA key. Jagex's original key is published here: [Jagex's login RSA key used from revision 186 to revision 597](https://rune-server.org/threads/jagexs-login-rsa-key-used-from-revision-186-to-revision-597.700119/).
```pem
RSA Private-Key: (512 bit, 2 primes)
modulus:
    00:88:c3:87:48:a5:82:28:f7:26:1c:dc:34:0b:56:
    91:d7:d0:97:5d:ee:0e:cd:b7:17:60:9e:6b:f9:71:
    eb:3f:e7:23:ef:9d:13:0e:46:86:81:37:39:76:8a:
    d9:47:2e:b4:6d:8b:fc:c0:42:c1:a5:fc:b0:5e:93:
    1f:63:2e:ea:5d
publicExponent:
    00:81:f3:90:b2:cf:8c:a7:03:9e:e5:07:97:59:51:
    d5:a0:b1:5a:87:bf:8b:3f:99:c9:66:83:41:18:c5:
    0f:d9:4d
privateExponent:
    57:1f:b0:62:04:8b:61:72:1e:bf:cf:1e:87:71:53:
    24:1b:70:c3:aa:26:ed:b0:f9:f0:6a:1b:2b:e0:7c:
    4e:45:ea:ba:4f:c3:56:ea:80:6c:be:d2:98:d3:86:
    13:59:0a:53:fd:e0:38:3c:3a:41:17:58:51:62:93:
    24:09:25:e5
prime1:
    00:d7:66:c4:5d:8d:54:12:48:e5:09:58:36:59:43:
    8a:d7:85:20:d0:a7:7c:7c:a6:b2:be:81:56:3a:85:
    13:6a:19
prime2:
    00:a2:8a:74:05:f9:2c:ac:fb:62:4e:cd:4c:7c:d0:
    e5:87:47:f2:6a:70:5e:9e:a9:cd:b4:bb:b3:e7:7c:
    1d:52:e5
exponent1:
    00:92:1c:92:74:e6:ee:1d:ce:1f:79:1b:c7:90:ea:
    02:dc:cb:de:d1:09:c8:3f:37:1f:71:0c:33:c1:91:
    4e:60:7d
exponent2:
    5b:eb:08:e5:ad:c3:37:00:81:b4:f1:54:95:ca:1c:
    42:4d:e5:30:4b:d7:24:e4:d6:8d:57:c2:cc:2c:5c:
    75:f5
coefficient:
    15:dc:1c:b7:a1:e8:dc:7d:a7:4c:3b:ed:87:0b:9d:
    1a:19:c4:d6:bc:1b:40:47:93:cb:d7:8e:00:c5:0c:
    49:26
-----BEGIN PRIVATE KEY-----
MIIBcgIBADANBgkqhkiG9w0BAQEFAASCAVwwggFYAgEAAkEAiMOHSKWCKPcmHNw0
C1aR19CXXe4OzbcXYJ5r+XHrP+cj750TDkaGgTc5dorZRy60bYv8wELBpfywXpMf
Yy7qXQIhAIHzkLLPjKcDnuUHl1lR1aCxWoe/iz+ZyWaDQRjFD9lNAkBXH7BiBIth
ch6/zx6HcVMkG3DDqibtsPnwahsr4HxOReq6T8NW6oBsvtKY04YTWQpT/eA4PDpB
F1hRYpMkCSXlAiEA12bEXY1UEkjlCVg2WUOK14Ug0Kd8fKayvoFWOoUTahkCIQCi
inQF+Sys+2JOzUx80OWHR/JqcF6eqc20u7PnfB1S5QIhAJIcknTm7h3OH3kbx5Dq
AtzL3tEJyD83H3EMM8GRTmB9AiBb6wjlrcM3AIG08VSVyhxCTeUwS9ck5NaNV8LM
LFx19QIgFdwct6Ho3H2nTDvthwudGhnE1rwbQEeTy9eOAMUMSSY=
-----END PRIVATE KEY-----
```
