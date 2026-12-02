# rs-lazarus

Decompiles RuneScape 2 client JARs into strict TypeScript projects that run in the browser.

## What it does

- Reads the client JAR, plus an optional loader JAR whose shared classes replace stub versions in the main one, and parses every class file.
- Inlines `jsr`/`ret` subroutines and gives each separately named local variable its own slot.
- Lifts stack bytecode into a typed IR, telling `boolean`, `byte`, `short`, `char` and `int` apart from how values are used.
- Removes obfuscation:
  - Jagex's `catch (RuntimeException)` error-reporting wrappers
  - ZKM flow flags and opaque predicates, including those that check dummy parameters
  - unused dummy parameters and write-only fields
  - XOR/NOT-obfuscated integer arithmetic and bitwise-operator wrapper methods
  - encoded string literals
- Moves statics that the obfuscator scattered into unrelated classes back to the class they belong to.
- Simplifies the IR: folds constant branches, merges blocks, collapses `StringBuffer` chains into string concatenation, folds array initializers and post-increments, and removes the temporaries the lifter introduced.
- Rebuilds control flow as `if`/`while`/`for`/`switch`/`try` with labeled `break`/`continue`, falling back to a `$pc` switch loop only for irreducible regions.
- Applies the mapping file (packages, classes, fields, methods, parameters, locals) and carries names across override groups. Unmapped names get Fernflower-style defaults (`class_1`, `method_1`, `var1`, `arg0`).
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
- Writes the boot code, reflection and JNI tables, `tsconfig.json`, `package.json` and `client.html`, bundles and minifies them into `dist/client.js`, and deletes stale files left by earlier runs.

## Usage

### Requirements

- Rust 1.95 or newer (the workspace uses edition 2024)
- [Bun](https://bun.sh), on `PATH` or named by the `BUN` environment variable, to bundle the client
- [zig](https://ziglang.org), to compile the WASM kernels. It is found through `--zig`, the `ZIG` environment variable, `PATH`, or the Python `ziglang` package.
- the runtime's packages (TypeScript and Terser), installed once with `bun install` in `std/`
- `ffmpeg`, only when using `--soundfont`

### Build

```sh
cargo build --release
```

The binary is `target/release/lazarus`.

### Decompile a client

```sh
lazarus decompile path/to/647/client.jar -o out/647 --rev 647 -m mappings/647.tsv
```

530 is the HD client. Its loader JAR holds the real versions of classes that are stubs in the main JAR:

```sh
lazarus decompile path/to/530/hd/runescape_gl.jar --overlay path/to/530/hd/loader_gl.jar \
    -o out/530 --rev 530 -m mappings/530.tsv
```

| Option                   | Meaning                                                                      |
|--------------------------|------------------------------------------------------------------------------|
| `-o, --out <dir>`        | where to write the TypeScript project (required)                             |
| `-m, --mapping <file>`   | mapping file (`.tsv`) with names for classes, members, parameters and locals |
| `--rev <label>`          | revision label used in provenance comments, e.g. `647`                       |
| `--overlay <jar>`        | loader JAR whose matching classes replace stub versions in the main JAR      |
| `--zig <path>`           | the `zig` compiler for the WASM kernels                                      |
| `--std-path <path>`      | path from the output directory to `std/` (default `../../std`)               |
| `--no-unscatter`         | leave scattered statics where the obfuscator put them                        |
| `--soundfont <file.sf2>` | SoundFont to Opus-encode and bake into the MIDI synth                        |
| `--ffmpeg <path>`        | the `ffmpeg` used to encode `--soundfont`                                    |
| `--built <YYYY-MM-DD>`   | when the client was built, for its notices (default: the jar's newest entry) |

The output directory holds `src/` (the client and the runtime modules it uses), `wasm/`, `dist/client.js`, `dist/jav_config.ws` (from the mapping's `applet` rows), `tools/` (the bundler, so `bun install && bun run build` rebuilds `dist/` there), `client.html`, `README.md`, `tsconfig.json` and `package.json`. The client takes its applet parameters only from the `jav_config.ws` its server serves next to the page, overridable in the page's query string, and does not start without one; each output's README lists the parameters (from the mapping's `applet` rows). To type-check it with the runtime's TypeScript, after installing its own packages (`@webgpu/types` for a client with the GPU driver):

```sh
(cd out/647 && bun install)
node std/node_modules/typescript/bin/tsc --noEmit -p out/647
```

### Other commands

```sh
# Report bytecode features and the JDK/native APIs that JARs use (--json for machine-readable
# output, --show-apis for the full list of referenced external methods and fields)
lazarus audit path/to/client.jar [more.jar ...]

# Write a mapping file that gives every name its Fernflower-style default, to fill in by hand
lazarus init-mapping path/to/client.jar -o mappings/new.tsv

# Show which scattered statics would move and where, without decompiling
# (--overlay and -m as for decompile; --verbose lists individual moves, up to --limit, default 40)
lazarus analyze-statics path/to/client.jar -m mappings/647.tsv --verbose
```
