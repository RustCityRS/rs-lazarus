//! Vendors the exact subset of `std/src/` modules needed by a decompiled client into
//! `out/<client>/src/std/` and compiles the C WASM kernels from `std/csrc/` via `zig cc`
//! directly into `out/<client>/wasm/`, producing a 100% self-contained standalone TypeScript
//! project with zero external dependencies. The repo's one prebuilt `.wasm` is the WasmGC build's
//! compiler (`std/tools/wasm/lazarus-wasm.wasm`, from `crates/lazarus-wasm`).

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use flate2::Compression;
use flate2::write::DeflateEncoder;

use crate::Result;
use crate::jdk_map::{ImportCollector, jdk_module_subpath};

/// Locate the workspace `std/` directory so we can vendor its TypeScript shims and WASM
/// kernels into the generated client.
pub fn locate_runtime_dir(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = explicit {
        let cleaned = raw.strip_prefix("file:").unwrap_or(raw);
        let p = PathBuf::from(cleaned);
        if p.join("src").join("index.ts").is_file() {
            return Some(p);
        }
    }
    let candidates = [
        PathBuf::from("std"),
        PathBuf::from("../std"),
        PathBuf::from("../../std"),
        PathBuf::from("../../../std"),
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std"),
    ];
    candidates
        .into_iter()
        .find(|p| p.join("src").join("index.ts").is_file())
}

/// Vendors ONLY the transitively-referenced runtime modules into `src_dir/std/`, and compiles
/// ONLY the C WASM kernels actually pulled in by the client's module graph via `zig cc`
/// directly into `out_dir/wasm/`.
///
/// Zero files are seeded blindly: `wgsl/*`, `gpu/*`, `natives/*`, and `web/audio.ts`
/// are included strictly when reachable from the emitted client classes or `src/boot.ts`.
///
/// With `wasm_build` (a client decompiled with Java types, for the WasmGC build), a client that
/// reaches `java.nio` or `sun.misc.Unsafe` also gets `natives/memory.ts`: the WasmGC build keeps
/// those classes' memory itself, direct buffers in native memory, and allocates it there.
#[allow(clippy::too_many_arguments)]
pub fn vendor_runtime_std(
    out_dir: &Path,
    src_dir: &Path,
    imports_list: &[&ImportCollector],
    jni_libraries: &[&JniLibrary],
    wasm_build: bool,
    explicit_runtime_path: Option<&str>,
    explicit_zig_path: Option<&str>,
    explicit_soundfont_path: Option<&str>,
    explicit_ffmpeg_path: Option<&str>,
) -> Result<usize> {
    let Some(runtime_dir) = locate_runtime_dir(explicit_runtime_path) else {
        return Err(crate::EmitError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "could not locate `std/` directory to vendor into `src/std/` (pass --std-path)",
        )));
    };
    let rt_src = runtime_dir.join("src");

    // 1. Seed strictly from actual `./std/...` imports in `src/boot.ts` and the emitted classes.
    let mut seeds: BTreeSet<String> = BTreeSet::new();

    // `boot.ts`, the page entry and the generated tables import the runtime directly. The page
    // (`page.ts`) is the same for every client, so what only it reaches is kept apart: it is
    // vendored, but it does not make the client need a WASM kernel (the page's player for old
    // clients' signlink music reaches the MIDI synthesizer, which only those clients use).
    let mut page_seeds: BTreeSet<String> = BTreeSet::new();
    for entry in [
        "boot.ts",
        "page.ts",
        "wasm-entry.ts",
        "$classpath.ts",
        "$reflection.ts",
        "$jni.ts",
    ] {
        let Ok(entry_src) = std::fs::read_to_string(src_dir.join(entry)) else {
            continue;
        };
        let into = if matches!(entry, "page.ts" | "wasm-entry.ts") {
            &mut page_seeds
        } else {
            &mut seeds
        };
        for spec in extract_relative_specifiers(&entry_src) {
            if let Some(sub) = spec.strip_prefix("./std/")
                && let Some(resolved) = resolve_runtime_module(&rt_src, Path::new(""), sub)
            {
                into.insert(resolved);
            } else if spec == "./std" {
                into.insert("index.ts".to_string());
            }
        }
    }

    let mut uses_jvm = false;
    for imp in imports_list {
        if !imp.jvm_values.is_empty() || !imp.jvm_types.is_empty() {
            uses_jvm = true;
        }
        if !imp.jni_values.is_empty() && rt_src.join("jvm/jni.ts").is_file() {
            seeds.insert("jvm/jni.ts".to_string());
        }
        for sym in &imp.wasm_values {
            let rel = match sym.as_str() {
                "Bzip2Wasm" => "natives/bzip2.ts",
                "InflateWasm" => "natives/inflate.ts",
                "TinyMidiWasm" => "natives/midi.ts",
                "WhirlpoolWasm" => "natives/whirlpool.ts",
                _ => continue,
            };
            if rt_src.join(rel).is_file() {
                seeds.insert(rel.to_string());
            }
        }
        for internal in imp.ext_values.iter().chain(imp.ext_types.iter()) {
            let sub = jdk_module_subpath(internal);
            let rel = format!("{sub}.ts");
            if rt_src.join(&rel).is_file() {
                seeds.insert(rel);
            }
        }
    }
    if uses_jvm {
        seeds.insert("jvm/index.ts".to_string());
    }

    // 2. Transitive closures over relative imports / exports / triple-slash references: what the
    // client itself reaches, and everything to vendor (that plus what the page reaches).
    let client_visited = runtime_closure(&rt_src, &seeds);
    seeds.extend(page_seeds);
    let mut visited = runtime_closure(&rt_src, &seeds);
    // The WasmGC build carries java.nio and Unsafe's memory access itself (tools/wasm/runtime):
    // direct buffers and Unsafe's blocks live in native memory, from natives/memory's allocator,
    // which takes back what is freed. Nothing the client imports reaches it.
    if wasm_build
        && ["java/nio/Buffer.ts", "sun/misc/Unsafe.ts"]
            .iter()
            .any(|f| visited.contains(*f))
        && rt_src.join("natives/memory.ts").is_file()
    {
        let memory = BTreeSet::from(["natives/memory.ts".to_string()]);
        visited.extend(runtime_closure(&rt_src, &memory));
    }

    // Include `wgsl/wgsl.d.ts` only if at least one `.wgsl` shader was actually pulled in.
    if visited.iter().any(|p| p.ends_with(".wgsl")) && rt_src.join("wgsl/wgsl.d.ts").is_file() {
        visited.insert("wgsl/wgsl.d.ts".to_string());
    }

    // 3. Clean stale `src/std/` and copy every reached file.
    let std_dir = src_dir.join("std");
    if std_dir.exists() {
        std::fs::remove_dir_all(&std_dir)?;
    }
    for rel in &visited {
        let src_file = rt_src.join(rel);
        let dst_file = std_dir.join(rel);
        if let Some(parent) = dst_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::copy(&src_file, &dst_file)?;
    }

    // 4. Compile ONLY the C WASM kernels whose TS wrappers the client itself reaches.
    let need_bzip = client_visited.contains("natives/bzip2.ts");
    let need_inflate = client_visited.contains("natives/inflate.ts");
    let need_midi = client_visited.contains("natives/midi.ts");
    let need_whirlpool = client_visited.contains("natives/whirlpool.ts");
    let need_image = client_visited.contains("natives/image.ts");
    let out_wasm = out_dir.join("wasm");
    if out_wasm.exists() {
        std::fs::remove_dir_all(&out_wasm)?;
    }
    if need_bzip
        || need_inflate
        || need_midi
        || need_whirlpool
        || need_image
        || !jni_libraries.is_empty()
    {
        let csrc_dir = runtime_dir.join("csrc");
        if csrc_dir.is_dir() {
            compile_wasm_kernels(
                &csrc_dir,
                &out_wasm,
                explicit_zig_path,
                explicit_soundfont_path,
                explicit_ffmpeg_path,
                need_bzip,
                need_inflate,
                need_midi,
                need_whirlpool,
                need_image,
                jni_libraries,
            )?;
        }
    }

    crate::notice::write_license(out_dir, &runtime_dir)?;

    // Remove any stale `dev-server.ts` left behind by older decompiler builds.
    let stale_dev_server = out_dir.join("dev-server.ts");
    if stale_dev_server.is_file() {
        let _ = std::fs::remove_file(&stale_dev_server);
    }

    Ok(visited.len())
}

/// The runtime modules (paths under `rt_src`) reachable from `seeds` through relative imports,
/// exports and triple-slash references, the seeds included.
fn runtime_closure(rt_src: &Path, seeds: &BTreeSet<String>) -> BTreeSet<String> {
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<String> = VecDeque::new();
    for s in seeds {
        if rt_src.join(s).is_file() && visited.insert(s.clone()) {
            queue.push_back(s.clone());
        }
    }
    while let Some(rel) = queue.pop_front() {
        if !rel.ends_with(".ts") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(rt_src.join(&rel)) else {
            continue;
        };
        let parent_dir = Path::new(&rel).parent().unwrap_or_else(|| Path::new(""));
        for spec in extract_relative_specifiers(&text) {
            if let Some(resolved) = resolve_runtime_module(rt_src, parent_dir, &spec)
                && visited.insert(resolved.clone())
            {
                queue.push_back(resolved);
            }
        }
    }
    visited
}

/// The WasmGC build's tools (`std/tools/wasm/`) a client decompiled with Java types gets, its
/// compiler (`lazarus-wasm.wasm`) included, so it can build the WasmGC client from its own
/// TypeScript (`bun tools/wasm/build.ts .`). Not `build-compiler.ts`, which builds that compiler
/// from rs-lazarus's crates.
const WASM_TOOLS: &[&str] = &[
    "build.ts",
    "frontend.ts",
    "backend.ts",
    "optimize.ts",
    "glue.ts",
    "lazarus-wasm.wasm",
];
/// `std/tools/wasm/`'s folder of runtime classes compiled into the module (frontend.ts `runtimeDir`).
const WASM_RUNTIME: &str = "runtime";

/// Copies the files under `from` (if it is a folder) to the same places under `to`.
fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    if !from.is_dir() {
        return Ok(());
    }
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_tree(&entry.path(), &to.join(entry.file_name()))?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// Copies `std/tools/` (the bundler) into `out_dir/tools/`, so the client can build its `dist/` from
/// its `src/` by itself, and returns `std/package.json`'s `devDependencies`, which that and
/// type-checking it take, for the client's own `package.json`. With `wasm_tools` (a client
/// decompiled with Java types), the WasmGC build's tools go to `out_dir/tools/wasm/`.
pub fn vendor_tools(
    out_dir: &Path,
    explicit_runtime_path: Option<&str>,
    wasm_tools: bool,
) -> Result<Vec<(String, String)>> {
    let Some(runtime_dir) = locate_runtime_dir(explicit_runtime_path) else {
        return Ok(Vec::new());
    };
    let tools = out_dir.join("tools");
    if tools.exists() {
        std::fs::remove_dir_all(&tools)?;
    }
    std::fs::create_dir_all(&tools)?;
    for entry in std::fs::read_dir(runtime_dir.join("tools"))? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            std::fs::copy(entry.path(), tools.join(entry.file_name()))?;
        }
    }
    let wasm_dir = runtime_dir.join("tools/wasm");
    if wasm_tools && wasm_dir.is_dir() {
        std::fs::create_dir_all(tools.join("wasm"))?;
        for name in WASM_TOOLS {
            let from = wasm_dir.join(name);
            if from.is_file() {
                std::fs::copy(&from, tools.join("wasm").join(name))?;
            }
        }
        // the runtime classes the module carries itself (java.nio, SoftReference, monitors),
        // which the front end compiles in place of std's
        copy_tree(
            &wasm_dir.join(WASM_RUNTIME),
            &tools.join("wasm").join(WASM_RUNTIME),
        )?;
    }
    let package = std::fs::read_to_string(runtime_dir.join("package.json"))?;
    let package: serde_json::Value = serde_json::from_str(&package).map_err(|e| {
        crate::EmitError::Io(std::io::Error::other(format!("std/package.json: {e}")))
    })?;
    Ok(package["devDependencies"]
        .as_object()
        .map(|deps| {
            deps.iter()
                .filter_map(|(name, version)| Some((name.clone(), version.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default())
}

/// Runs `std/tools/bundle.ts` to build the browser client in `dist/` from the emitted sources.
pub fn bundle_client(out_dir: &Path, explicit_runtime_path: Option<&str>) -> Result<()> {
    let runtime_dir = locate_runtime_dir(explicit_runtime_path).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "could not locate std/ (pass --std-path)",
        )
    })?;
    let bundler = runtime_dir.join("tools/bundle.ts");
    if !bundler.is_file() {
        return Ok(());
    }
    let bun = std::env::var_os("BUN").unwrap_or_else(|| "bun".into());
    let output = Command::new(&bun)
        .arg(bundler)
        .arg(out_dir)
        .output()
        .map_err(|e| {
            let bun = bun.to_string_lossy();
            std::io::Error::new(
                e.kind(),
                format!("failed to invoke `{bun}` to bundle client.js: {e}"),
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(crate::EmitError::Io(std::io::Error::other(format!(
            "failed to bundle client.js (exit {:?}):\n{stdout}{stderr}",
            output.status.code()
        ))));
    }
    Ok(())
}

/// Runs `std/tools/wasm/build.ts` to build the WasmGC client in `dist/` from the emitted sources.
pub fn build_wasm_client(out_dir: &Path, explicit_runtime_path: Option<&str>) -> Result<()> {
    let runtime_dir = locate_runtime_dir(explicit_runtime_path).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "could not locate std/ (pass --std-path)",
        )
    })?;
    let build = runtime_dir.join("tools/wasm/build.ts");
    if !build.is_file() {
        return Err(crate::EmitError::Io(std::io::Error::other(format!(
            "{} not found: the WasmGC build needs std's tools/wasm",
            build.display()
        ))));
    }
    let bun = std::env::var_os("BUN").unwrap_or_else(|| "bun".into());
    let output = Command::new(&bun)
        .arg(build)
        .arg(out_dir)
        .output()
        .map_err(|e| {
            let bun = bun.to_string_lossy();
            std::io::Error::new(
                e.kind(),
                format!("failed to invoke `{bun}` to build the WasmGC client: {e}"),
            )
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(crate::EmitError::Io(std::io::Error::other(format!(
            "failed to build the WasmGC client (exit {:?}):\n{stdout}{stderr}",
            output.status.code()
        ))));
    }
    Ok(())
}

fn locate_zig(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        let pb = PathBuf::from(p);
        if is_executable_zig(&pb) {
            return Some(pb);
        }
    }
    if let Ok(env_zig) = std::env::var("ZIG") {
        let pb = PathBuf::from(env_zig);
        if is_executable_zig(&pb) {
            return Some(pb);
        }
    }
    let path_zig = PathBuf::from("zig");
    if is_executable_zig(&path_zig) {
        return Some(path_zig);
    }
    // Optional fallback: Python `ziglang` package (`python -m ziglang`)
    for py in ["python", "python3"] {
        if let Ok(out) = Command::new(py)
            .args([
                "-c",
                "import ziglang, os; print(os.path.join(os.path.dirname(ziglang.__file__), 'zig.exe' if os.name == 'nt' else 'zig'))",
            ])
            .output()
            && out.status.success()
        {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            let pb = PathBuf::from(s);
            if is_executable_zig(&pb) {
                return Some(pb);
            }
        }
    }
    None
}

fn is_executable_zig(path: &Path) -> bool {
    Command::new(path)
        .arg("version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn run_zig_cc(zig: &Path, args: &[&str], label: &str) -> Result<()> {
    let output = Command::new(zig)
        .arg("cc")
        .args(args)
        .output()
        .map_err(|e| {
            crate::EmitError::Io(std::io::Error::new(
                e.kind(),
                format!("failed to invoke `{}` for {label}: {e}", zig.display()),
            ))
        })?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(crate::EmitError::Io(std::io::Error::other(format!(
            "`zig cc` failed while building {label} (exit {:?}):\n{stdout}{stderr}",
            output.status.code()
        ))));
    }
    Ok(())
}

/// Compiles ONLY the requested C WASM kernels from `std/csrc/` directly into `out_wasm/`
/// in parallel using `zig cc`.
#[allow(clippy::too_many_arguments)]
fn compile_wasm_kernels(
    csrc_dir: &Path,
    out_wasm: &Path,
    explicit_zig_path: Option<&str>,
    explicit_soundfont_path: Option<&str>,
    explicit_ffmpeg_path: Option<&str>,
    need_bzip: bool,
    need_inflate: bool,
    need_midi: bool,
    need_whirlpool: bool,
    need_image: bool,
    jni_libraries: &[&JniLibrary],
) -> Result<()> {
    let Some(zig) = locate_zig(explicit_zig_path) else {
        return Err(crate::EmitError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "could not locate `zig` compiler to build WASM kernels from `std/csrc/` \
             (install `zig` on PATH, set the `ZIG` environment variable, or pass `--zig <path>`)",
        )));
    };

    std::fs::create_dir_all(out_wasm)?;

    std::thread::scope(|scope| -> Result<()> {
        let h_bzip = need_bzip.then(|| scope.spawn(|| build_js5_bzip(&zig, csrc_dir, out_wasm)));
        let h_inflate =
            need_inflate.then(|| scope.spawn(|| build_js5_inflate(&zig, csrc_dir, out_wasm)));
        let h_whirlpool =
            need_whirlpool.then(|| scope.spawn(|| build_js5_whirlpool(&zig, csrc_dir, out_wasm)));
        let h_image =
            need_image.then(|| scope.spawn(|| build_image_decode(&zig, csrc_dir, out_wasm)));
        let h_midi = need_midi.then(|| {
            scope.spawn(|| {
                build_tinymidipcm(
                    &zig,
                    csrc_dir,
                    out_wasm,
                    explicit_soundfont_path,
                    explicit_ffmpeg_path,
                )
            })
        });

        if let Some(h) = h_bzip {
            h.join().map_err(|_| {
                crate::EmitError::Io(std::io::Error::other("js5-bzip thread panicked"))
            })??;
        }
        if let Some(h) = h_inflate {
            h.join().map_err(|_| {
                crate::EmitError::Io(std::io::Error::other("js5-inflate thread panicked"))
            })??;
        }
        if let Some(h) = h_whirlpool {
            h.join().map_err(|_| {
                crate::EmitError::Io(std::io::Error::other("js5-whirlpool thread panicked"))
            })??;
        }
        if let Some(h) = h_image {
            h.join().map_err(|_| {
                crate::EmitError::Io(std::io::Error::other("image-decode thread panicked"))
            })??;
        }
        let h_jni: Vec<_> = jni_libraries
            .iter()
            .map(|lib| scope.spawn(|| build_jni_library(&zig, csrc_dir, out_wasm, lib)))
            .collect();

        if let Some(h) = h_midi {
            h.join().map_err(|_| {
                crate::EmitError::Io(std::io::Error::other("tinymidipcm thread panicked"))
            })??;
        }
        for h in h_jni {
            h.join().map_err(|_| {
                crate::EmitError::Io(std::io::Error::other("JNI library thread panicked"))
            })??;
        }
        Ok(())
    })
}

/// A native library built from `std/csrc/<csrc_dir>` against the JNI bridge in
/// `std/csrc/jni`, and the runtime module (`std/src/<ts_module>.ts`, or its `index.ts`) that
/// instantiates it.
pub struct JniLibrary {
    /// The name the client loads it under: `sw3d` for `sw3d.dll` / `libsw3d.so`.
    pub name: &'static str,
    pub csrc_dir: &'static str,
    pub ts_module: &'static str,
    pub ts_export: &'static str,
    /// JVM internal package prefixes of classes whose natives keep their names in every revision.
    /// A client declaring natives there gets the library with no mapping rows, and its natives link
    /// by their own JNI names. Empty for a library bound through the mapping's `jni` rows.
    pub packages: &'static [&'static str],
    /// Directories under `csrc_dir` whose `.c` files are compiled (each without its
    /// subdirectories); `""` is `csrc_dir` itself.
    pub source_dirs: &'static [&'static str],
    /// Include directories under `csrc_dir`.
    pub include_dirs: &'static [&'static str],
    /// Compiler flags of this library's own.
    pub cflags: &'static [&'static str],
    /// Whether it works in the client's native memory (`std/src/natives/memory.ts`), which it
    /// imports, with `malloc` from `csrc/native-memory`, instead of a memory of its own: for a
    /// library that writes into buffers other native libraries allocate.
    pub shared_memory: bool,
}

pub const JNI_LIBRARIES: &[JniLibrary] = &[
    JniLibrary {
        name: "sw3d",
        csrc_dir: "sw3d",
        ts_module: "natives/jagex3/sw3d",
        ts_export: "Sw3dLibrary",
        packages: &[],
        source_dirs: &[""],
        include_dirs: &[""],
        cflags: &["-DSW3D_WASM"],
        shared_memory: false,
    },
    // Jagex's JNI binding of Xiph's Ogg, Theora and Vorbis decoders (the videos), over the
    // upstream libraries vendored in `xiph/`. Flags from client-ts's 3rdparty/jagtheora/build.py.
    JniLibrary {
        name: "jagtheora",
        csrc_dir: "jagtheora",
        ts_module: "natives/jagtheora",
        ts_export: "JagtheoraLibrary",
        packages: &["jagtheora/"],
        source_dirs: &[
            "misc",
            "ogg",
            "theora",
            "vorbis",
            "xiph/ogg/lib",
            "xiph/theora/lib",
            "xiph/vorbis/lib",
        ],
        include_dirs: &[
            "",
            "xiph/ogg/include",
            "xiph/theora/include",
            "xiph/vorbis/include",
        ],
        cflags: &[
            "-fno-signed-zeros",
            "-DHAVE_ALLOCA_H",
            "-Wno-deprecated-non-prototype",
            "-Wno-shift-negative-value",
            "-Wno-shift-op-parentheses",
            "-Wno-bitwise-op-parentheses",
            "-Wno-parentheses",
        ],
        shared_memory: false,
    },
    // Fills the X toolkits' (GLX, Direct3D) vertex buffers in jaclib heap buffers and mapped GL
    // buffers, so it shares their memory. Its float steps must stay single precision, uncontracted.
    JniLibrary {
        name: "hw3d",
        csrc_dir: "hw3d",
        ts_module: "natives/jagex3/hw3d",
        ts_export: "Hw3dLibrary",
        packages: &["jagex3/graphics2/hw/"],
        source_dirs: &["jagex3/graphics2/hw"],
        include_dirs: &[""],
        cflags: &["-ffp-contract=off"],
        shared_memory: true,
    },
];

impl JniLibrary {
    /// Every `.c` file the library is built from.
    fn sources(&self, csrc_dir: &Path) -> Vec<PathBuf> {
        let dir = csrc_dir.join(self.csrc_dir);
        self.source_dirs
            .iter()
            .flat_map(|sub| c_sources(&dir.join(sub)))
            .collect()
    }
}

/// The JNI libraries the runtime has code for that `classes` declare natives for by package (see
/// `JniLibrary::packages`).
pub fn jni_libraries_by_package(
    explicit_runtime_path: Option<&str>,
    classes: &[lazarus_classfile::ClassFile],
) -> Vec<&'static JniLibrary> {
    let Some(runtime_dir) = locate_runtime_dir(explicit_runtime_path) else {
        return Vec::new();
    };
    let csrc = runtime_dir.join("csrc");
    JNI_LIBRARIES
        .iter()
        .filter(|lib| {
            !lib.packages.is_empty()
                && !jni_exports(&lib.sources(&csrc)).is_empty()
                && classes.iter().any(|cf| {
                    lib.packages.iter().any(|p| cf.this_class.starts_with(p))
                        && cf.methods.iter().any(|m| m.access_flags.is_native())
                })
        })
        .collect()
}

/// A native library implemented in TypeScript (`std/src/<ts_module>`). A client gets it when it
/// declares natives in the packages the library provides, whose class names its natives keep in
/// every revision (no mapping needed).
pub struct ScriptLibrary {
    /// The name the client loads it under: `jaggl` for `jaggl.dll` / `libjaggl.so`.
    pub name: &'static str,
    /// JVM internal package prefixes of the classes whose natives it provides.
    pub packages: &'static [&'static str],
    pub ts_module: &'static str,
    pub ts_export: &'static str,
}

pub const SCRIPT_LIBRARIES: &[ScriptLibrary] = &[
    ScriptLibrary {
        name: "jaclib",
        packages: &["jaclib/"],
        ts_module: "natives/jaclib",
        ts_export: "JaclibLibrary",
    },
    ScriptLibrary {
        name: "jaggl",
        packages: &["jaggl/"],
        ts_module: "natives/jaggl",
        ts_export: "JagglLibrary",
    },
    ScriptLibrary {
        name: "jagdx",
        packages: &["jagdx/"],
        ts_module: "natives/jagdx",
        ts_export: "JagdxLibrary",
    },
];

/// The script libraries the runtime has code for that `classes` declare natives for.
pub fn script_libraries_for(
    explicit_runtime_path: Option<&str>,
    classes: &[lazarus_classfile::ClassFile],
) -> Vec<&'static ScriptLibrary> {
    let Some(runtime_dir) = locate_runtime_dir(explicit_runtime_path) else {
        return Vec::new();
    };
    let src = runtime_dir.join("src");
    SCRIPT_LIBRARIES
        .iter()
        .filter(|lib| {
            let has_code = src.join(format!("{}.ts", lib.ts_module)).is_file()
                || src.join(lib.ts_module).join("index.ts").is_file();
            has_code
                && classes.iter().any(|cf| {
                    lib.packages.iter().any(|p| cf.this_class.starts_with(p))
                        && cf.methods.iter().any(|m| m.access_flags.is_native())
                })
        })
        .collect()
}

/// How this client binds to a JNI library whose exports and callbacks are named after the library
/// rather than after any client: the `jni` rows of the revision's mapping.
pub struct JniBinding {
    pub library: &'static JniLibrary,
    /// `owner.name(descriptor)` of a client native -> the library's `Class.name` for it.
    pub natives: Vec<(String, String)>,
    /// The library's name for a client member -> the member's JVM name, methods as
    /// `name(params)ret` and fields as `name:descriptor`.
    pub members: Vec<(String, String)>,
}

/// The members a client's classes declare, for checking `jni` rows against it.
#[derive(Default)]
struct DeclaredMembers {
    natives: HashSet<(String, String, String)>,
    /// class -> its `name(params)ret` methods and `name:descriptor` fields.
    members: HashMap<String, HashSet<String>>,
    supers: HashMap<String, String>,
}

impl DeclaredMembers {
    fn of(classes: &[lazarus_classfile::ClassFile]) -> Self {
        let mut out = DeclaredMembers::default();
        for cf in classes {
            let own = out.members.entry(cf.this_class.clone()).or_default();
            for m in &cf.methods {
                own.insert(format!("{}{}", m.name, m.descriptor));
                if m.access_flags.is_native() {
                    out.natives.insert((
                        cf.this_class.clone(),
                        m.name.clone(),
                        m.descriptor.clone(),
                    ));
                }
            }
            for f in &cf.fields {
                own.insert(format!("{}:{}", f.name, f.descriptor));
            }
            if let Some(sup) = &cf.super_class {
                out.supers.insert(cf.this_class.clone(), sup.clone());
            }
        }
        out
    }

    fn is_native(&self, owner: &str, name: &str, desc: &str) -> bool {
        self.natives
            .contains(&(owner.to_string(), name.to_string(), desc.to_string()))
    }

    /// Whether an object of `owner` has `member` (`name(params)ret` or `name:descriptor`): declared
    /// there or inherited.
    fn reaches(&self, owner: &str, member: &str) -> bool {
        let mut cur = Some(owner);
        let mut steps = 0;
        while let Some(cls) = cur
            && steps < 64
        {
            if self.members.get(cls).is_some_and(|m| m.contains(member)) {
                return true;
            }
            cur = self.supers.get(cls).map(String::as_str);
            steps += 1;
        }
        false
    }
}

/// The JNI libraries this client binds to, from the `jni` rows of its mapping: a library is used
/// when at least one native is bound to it. A row naming something the client does not declare is
/// reported and left out; one naming an export the library does not have is an error.
pub fn jni_bindings_for(
    explicit_runtime_path: Option<&str>,
    classes: &[lazarus_classfile::ClassFile],
    mappings: &lazarus_mapping::MappingSet,
) -> Result<Vec<JniBinding>> {
    let rows: Vec<(&str, &str, &str, &lazarus_mapping::JniMapping)> = mappings
        .classes
        .iter()
        .flat_map(|(owner, cm)| {
            cm.jni
                .iter()
                .map(move |((name, desc), jm)| (owner.as_str(), name.as_str(), desc.as_str(), jm))
        })
        .collect();
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    for (owner, name, desc, jm) in &rows {
        if !JNI_LIBRARIES.iter().any(|l| l.name == jm.library) {
            eprintln!(
                "warning: mapping binds {owner}.{name}{desc} to {}, which the runtime has no code for",
                jm.library
            );
        }
    }
    let Some(runtime_dir) = locate_runtime_dir(explicit_runtime_path) else {
        return Ok(Vec::new());
    };
    let declared = DeclaredMembers::of(classes);
    let mut out = Vec::new();
    for library in JNI_LIBRARIES {
        let exports = jni_exports(&library.sources(&runtime_dir.join("csrc")));
        let mut binding = JniBinding {
            library,
            natives: Vec::new(),
            members: Vec::new(),
        };
        let mut missing: Vec<String> = Vec::new();
        for &(owner, name, desc, jm) in rows.iter().filter(|r| r.3.library == library.name) {
            let is_method = desc.starts_with('(');
            if is_method && !jm.target.contains('(') {
                // A native: `Class.name` -> `Java_<library>_<Class>_<name>`.
                if !declared.is_native(owner, name, desc) {
                    missing.push(format!("native {owner}.{name}{desc}"));
                    continue;
                }
                let (class, method) = jm.target.split_once('.').unwrap_or_default();
                let symbol = jni_short_name(&format!("{}/{class}", library.name), method);
                if !exports.contains(&symbol) {
                    return Err(invalid_data(format!(
                        "the mapping binds {owner}.{name}{desc} to {}:{}, but {} exports no {symbol}",
                        library.name, jm.target, library.name
                    )));
                }
                binding
                    .natives
                    .push((format!("{owner}.{name}{desc}"), jm.target.clone()));
            } else {
                let member = if is_method {
                    format!("{name}{desc}")
                } else {
                    format!("{name}:{desc}")
                };
                if !declared.reaches(owner, &member) {
                    missing.push(format!("{owner}.{member}"));
                    continue;
                }
                binding.members.push((jm.target.clone(), member));
            }
        }
        if !missing.is_empty() {
            let shown: Vec<&str> = missing.iter().take(5).map(String::as_str).collect();
            eprintln!(
                "warning: {} of the mapping's {} bindings are not in this client and are left out: {}{}",
                missing.len(),
                library.name,
                shown.join(", "),
                if missing.len() > shown.len() {
                    ", ..."
                } else {
                    ""
                }
            );
        }
        if !binding.natives.is_empty() {
            out.push(binding);
        }
    }
    Ok(out)
}

fn invalid_data(msg: String) -> crate::EmitError {
    crate::EmitError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, msg))
}

/// The short JNI symbol of a native method: `Java_<class>_<method>` with JNI's escapes.
pub(crate) fn jni_short_name(owner: &str, name: &str) -> String {
    fn mangle(s: &str, out: &mut String) {
        for ch in s.chars() {
            match ch {
                '/' => out.push('_'),
                '_' => out.push_str("_1"),
                ';' => out.push_str("_2"),
                '[' => out.push_str("_3"),
                c if c.is_ascii_alphanumeric() => out.push(c),
                c => {
                    let _ = std::fmt::Write::write_fmt(out, format_args!("_0{:04x}", c as u32));
                }
            }
        }
    }
    let mut out = String::from("Java_");
    mangle(owner, &mut out);
    out.push('_');
    mangle(name, &mut out);
    out
}

/// Every `JNICALL Java_*` function named in `sources`.
fn jni_exports(sources: &[PathBuf]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for path in sources {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let mut rest = text.as_str();
        while let Some(at) = rest.find("JNICALL") {
            rest = &rest[at + "JNICALL".len()..];
            let name: String = rest
                .trim_start()
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if name.starts_with("Java_") {
                out.insert(name);
            }
        }
    }
    out
}

fn c_sources(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.extension().is_some_and(|x| x == "c"))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// Deterministic 128-bit content-hashed cache for compiled WASM kernels. Hashes the `zig` version,
/// kernel name, extra compiler args, and every `.c`/`.h` file under `subdirs` of `csrc_dir`, so
/// repeated builds against unchanged C sources reuse the `.wasm` bytes atomically.
fn cached_wasm<F>(
    zig: &Path,
    csrc_dir: &Path,
    name: &str,
    subdirs: &[&str],
    extra_key: &[String],
    out_file: &Path,
    build: F,
) -> Result<()>
where
    F: FnOnce() -> Result<()>,
{
    fn fnv_mix(h1: &mut u64, h2: &mut u64, bytes: &[u8]) {
        for &b in bytes {
            *h1 ^= b as u64;
            *h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
            *h2 ^= (b as u64).wrapping_add(0x9e);
            *h2 = h2.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
        *h1 ^= 0xff;
        *h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        *h2 ^= 0xff;
        *h2 = h2.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }

    fn collect_ch_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_ch_files(&path, out);
            } else if matches!(path.extension().and_then(|e| e.to_str()), Some("c" | "h")) {
                out.push(path);
            }
        }
    }

    let cache_path = (|| -> Option<PathBuf> {
        let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
        let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
        let zig_ver = Command::new(zig)
            .arg("version")
            .output()
            .ok()
            .filter(|o| o.status.success())?;
        fnv_mix(&mut h1, &mut h2, &zig_ver.stdout);
        fnv_mix(&mut h1, &mut h2, name.as_bytes());
        for a in extra_key {
            fnv_mix(&mut h1, &mut h2, a.as_bytes());
        }
        let mut files = Vec::new();
        for sub in subdirs {
            collect_ch_files(&csrc_dir.join(sub), &mut files);
        }
        files.sort();
        for path in files {
            let rel = path.strip_prefix(csrc_dir).unwrap_or(&path);
            fnv_mix(&mut h1, &mut h2, rel.to_string_lossy().as_bytes());
            let data = std::fs::read(&path).ok()?;
            fnv_mix(&mut h1, &mut h2, &data);
        }
        Some(
            std::env::temp_dir()
                .join("lazarus-wasm-cache")
                .join(format!("{name}-{h1:016x}{h2:016x}.wasm")),
        )
    })();

    if let Some(ref cached) = cache_path
        && cached.is_file()
        && std::fs::copy(cached, out_file).is_ok()
    {
        return Ok(());
    }

    build()?;

    if let Some(cached) = cache_path
        && let Some(parent) = cached.parent()
        && std::fs::create_dir_all(parent).is_ok()
    {
        let tmp = parent.join(format!(
            ".{name}-{}-{:?}.tmp",
            std::process::id(),
            std::thread::current().id()
        ));
        if std::fs::copy(out_file, &tmp).is_ok() && std::fs::rename(&tmp, &cached).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
    Ok(())
}

fn build_jni_library(zig: &Path, csrc_dir: &Path, out_wasm: &Path, lib: &JniLibrary) -> Result<()> {
    let dir = csrc_dir.join(lib.csrc_dir);
    let jni_dir = csrc_dir.join("jni");
    let native_memory_dir = csrc_dir.join("native-memory");
    let mut sources = lib.sources(csrc_dir);
    let exports: Vec<String> = jni_exports(&sources)
        .into_iter()
        .map(|s| format!("-Wl,--export={s}"))
        .collect();
    sources.push(jni_dir.join("jni_host.c"));
    if lib.shared_memory {
        sources.extend(c_sources(&native_memory_dir));
    }
    let out_file = out_wasm.join(format!("{}.wasm", lib.name));

    // Flags from client-ts's 3rdparty/sw3d/build.py: the float code must stay IEEE-exact (no
    // -ffast-math), and saturating float-to-int is part of its pixel-parity contract.
    let mut args: Vec<String> = [
        "-target",
        "wasm32-wasi",
        "-mexec-model=reactor",
        "-O3",
        "-flto",
        "-std=gnu11",
        "-mnontrapping-fptoint",
        "-mbulk-memory",
        "-msimd128",
        "-D_GNU_SOURCE",
        "-Wl,--strip-all",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let memory: &[&str] = if lib.shared_memory {
        // The client's native memory, imported: static data and a 256 KiB stack fit below its first
        // block (natives/memory.ts RESERVED), which the loader checks against __heap_base.
        &[
            "-Wl,--import-memory",
            "-Wl,--export-memory",
            "-Wl,-z,stack-size=262144",
            "-Wl,--export=__heap_base",
        ]
    } else {
        // Zig 0.13 reads these as hexadecimal: 16 MiB initial, 1 GiB maximum.
        &[
            "-Wl,-z,stack-size=1048576",
            "-Wl,--initial-memory=0x1000000",
            "-Wl,--max-memory=0x40000000",
        ]
    };
    args.extend(memory.iter().map(|s| s.to_string()));
    args.extend(lib.cflags.iter().map(|s| s.to_string()));
    if lib.csrc_dir == "sw3d" {
        args.push("-include".to_string());
        args.push(dir.join("sw3d_wasm.h").to_string_lossy().into_owned());
    }
    for include in lib.include_dirs {
        args.push("-I".to_string());
        args.push(dir.join(include).to_string_lossy().into_owned());
    }
    args.push("-I".to_string());
    args.push(jni_dir.to_string_lossy().into_owned());
    if lib.shared_memory {
        args.push("-I".to_string());
        args.push(native_memory_dir.to_string_lossy().into_owned());
    }
    args.extend(exports);
    args.extend(sources.iter().map(|p| p.to_string_lossy().into_owned()));

    let mut subdirs = vec![lib.csrc_dir, "jni"];
    if lib.shared_memory {
        subdirs.push("native-memory");
    }
    cached_wasm(zig, csrc_dir, lib.name, &subdirs, &args, &out_file, || {
        let mut full_args = args.clone();
        full_args.push("-o".to_string());
        full_args.push(out_file.to_string_lossy().into_owned());
        let arg_refs: Vec<&str> = full_args.iter().map(String::as_str).collect();
        run_zig_cc(zig, &arg_refs, &format!("{}.wasm", lib.name))
    })
}

fn build_js5_bzip(zig: &Path, csrc_dir: &Path, out_wasm: &Path) -> Result<()> {
    let dir = csrc_dir.join("js5-bzip");
    let output_c = dir.join("output.c");
    if !output_c.is_file() {
        return Ok(());
    }
    let out_file = out_wasm.join("js5-bzip.wasm");
    cached_wasm(
        zig,
        csrc_dir,
        "js5-bzip",
        &["js5-bzip"],
        &[],
        &out_file,
        || {
            let inc = dir.join("bzip2");
            let obj = out_wasm.join(".js5-bzip.o");
            let inc_s = inc.to_string_lossy();
            let src_s = output_c.to_string_lossy();
            let obj_s = obj.to_string_lossy();
            let out_s = out_file.to_string_lossy();

            let res = (|| -> Result<()> {
                run_zig_cc(
                    zig,
                    &[
                        "-target",
                        "wasm32-wasi",
                        "-O3",
                        "-flto",
                        "-mbulk-memory",
                        "-fno-ident",
                        "-DBZ_NO_STDIO",
                        "-I",
                        &inc_s,
                        "-c",
                        &src_s,
                        "-o",
                        &obj_s,
                    ],
                    "js5-bzip.o",
                )?;
                run_zig_cc(
                    zig,
                    &[
                        "-target",
                        "wasm32-freestanding",
                        "-O3",
                        "-flto",
                        "-mbulk-memory",
                        "-nostdlib",
                        "-Wl,--no-entry",
                        "-Wl,--strip-all",
                        "-Wl,-z,stack-size=16384",
                        "-Wl,--export-memory",
                        "-Wl,--export=staging",
                        "-Wl,--export=output_state",
                        "-Wl,--export=write_output",
                        "-Wl,--export=decompress_stream",
                        &obj_s,
                        "-o",
                        &out_s,
                    ],
                    "js5-bzip.wasm",
                )
            })();
            let _ = std::fs::remove_file(&obj);
            res
        },
    )
}

/// The IJG libjpeg 6b sources a decoder links (`std/csrc/image-decode/jpeg-6b`): jerror.c and
/// jdatasrc.c are replaced by decoder.c's error manager and memory source.
const LIBJPEG_DECODER: [&str; 24] = [
    "jdapimin.c",
    "jdapistd.c",
    "jcomapi.c",
    "jdcoefct.c",
    "jdcolor.c",
    "jddctmgr.c",
    "jdhuff.c",
    "jdinput.c",
    "jdmainct.c",
    "jdmarker.c",
    "jdmaster.c",
    "jdmerge.c",
    "jdphuff.c",
    "jdpostct.c",
    "jdsample.c",
    "jidctint.c",
    "jidctfst.c",
    "jidctflt.c",
    "jidctred.c",
    "jquant1.c",
    "jquant2.c",
    "jutils.c",
    "jmemmgr.c",
    "jmemnobs.c",
];

/// PNG (over js5-inflate's zlib) and JPEG (libjpeg 6b) decoding for ImageIO and
/// Toolkit.createImage (`std/csrc/image-decode`, `std/src/natives/image.ts`). Each file compiles
/// against wasi-libc's headers; the link has no libc: decoder.c supplies malloc, and
/// -mbulk-memory makes memcpy and memset instructions.
fn build_image_decode(zig: &Path, csrc_dir: &Path, out_wasm: &Path) -> Result<()> {
    let dir = csrc_dir.join("image-decode");
    let decoder_c = dir.join("decoder.c");
    if !decoder_c.is_file() {
        return Ok(());
    }
    let out_file = out_wasm.join("image-decode.wasm");
    cached_wasm(
        zig,
        csrc_dir,
        "image-decode",
        &["image-decode", "js5-inflate/zlib"],
        &[],
        &out_file,
        || {
            let jpeg_dir = dir.join("jpeg-6b");
            let zlib_dir = csrc_dir.join("js5-inflate").join("zlib");
            let mut sources = vec![decoder_c.clone()];
            sources.extend(LIBJPEG_DECODER.iter().map(|f| jpeg_dir.join(f)));
            sources.extend(
                [
                    "inflate.c",
                    "inftrees.c",
                    "inffast.c",
                    "adler32.c",
                    "zutil.c",
                ]
                .iter()
                .map(|f| zlib_dir.join(f)),
            );
            let obj_dir = out_wasm.join("image-decode-obj");
            std::fs::create_dir_all(&obj_dir)?;
            let includes = [&dir, &jpeg_dir, &zlib_dir].map(|d| d.to_string_lossy().into_owned());
            let objects: Vec<_> = sources
                .iter()
                .map(|s| {
                    obj_dir
                        .join(s.file_stem().unwrap_or_default())
                        .with_extension("o")
                })
                .collect();
            let res = (|| -> Result<()> {
                std::thread::scope(|scope| -> Result<()> {
                    let jobs: Vec<_> = sources
                        .iter()
                        .zip(&objects)
                        .map(|(source, object)| {
                            let includes = &includes;
                            scope.spawn(move || {
                                let src = source.to_string_lossy();
                                let obj = object.to_string_lossy();
                                run_zig_cc(
                                    zig,
                                    &[
                                        "-target",
                                        "wasm32-wasi",
                                        "-O3",
                                        "-flto",
                                        "-mbulk-memory",
                                        "-fno-ident",
                                        "-Wno-shift-negative-value",
                                        "-DZ_SOLO",
                                        "-DNO_GZIP",
                                        "-DZLIB_CONST",
                                        "-I",
                                        &includes[0],
                                        "-I",
                                        &includes[1],
                                        "-I",
                                        &includes[2],
                                        "-c",
                                        &src,
                                        "-o",
                                        &obj,
                                    ],
                                    "image-decode.wasm",
                                )
                            })
                        })
                        .collect();
                    for job in jobs {
                        job.join().map_err(|_| {
                            crate::EmitError::Io(std::io::Error::other(
                                "image-decode compile panicked",
                            ))
                        })??;
                    }
                    Ok(())
                })?;
                let out_s = out_file.to_string_lossy().into_owned();
                let object_s: Vec<String> = objects
                    .iter()
                    .map(|o| o.to_string_lossy().into_owned())
                    .collect();
                let mut args: Vec<&str> = vec![
                    "-target",
                    "wasm32-freestanding",
                    "-O3",
                    "-flto",
                    "-mbulk-memory",
                    "-nostdlib",
                    "-Wl,--no-entry",
                    "-Wl,--strip-all",
                    "-Wl,-z,stack-size=65536",
                    "-Wl,--export-memory",
                    "-Wl,--export=input",
                    "-Wl,--export=output",
                    "-Wl,--export=width",
                    "-Wl,--export=height",
                    "-Wl,--export=components",
                    "-Wl,--export=jpeg_error",
                    "-Wl,--export=decode_png",
                    "-Wl,--export=decode_jpeg",
                ];
                args.extend(object_s.iter().map(String::as_str));
                args.push("-o");
                args.push(&out_s);
                run_zig_cc(zig, &args, "image-decode.wasm")
            })();
            let _ = std::fs::remove_dir_all(&obj_dir);
            res
        },
    )
}

fn build_js5_inflate(zig: &Path, csrc_dir: &Path, out_wasm: &Path) -> Result<()> {
    let dir = csrc_dir.join("js5-inflate");
    let inflater_c = dir.join("inflater.c");
    if !inflater_c.is_file() {
        return Ok(());
    }
    let out_file = out_wasm.join("js5-inflate.wasm");
    cached_wasm(
        zig,
        csrc_dir,
        "js5-inflate",
        &["js5-inflate"],
        &[],
        &out_file,
        || {
            let zdir = dir.join("zlib");
            let z_s = zdir.to_string_lossy();
            let inf_s = inflater_c.to_string_lossy();
            let out_s = out_file.to_string_lossy();
            let z_files: Vec<String> = [
                "inflate.c",
                "inftrees.c",
                "inffast.c",
                "adler32.c",
                "zutil.c",
            ]
            .iter()
            .map(|f| zdir.join(f).to_string_lossy().into_owned())
            .collect();

            let mut args: Vec<&str> = vec![
                "-target",
                "wasm32-freestanding",
                "-O3",
                "-flto",
                "-mbulk-memory",
                "-nostdlib",
                "-DZ_SOLO",
                "-DNO_GZIP",
                "-DZLIB_CONST",
                "-fno-ident",
                "-Wl,--no-entry",
                "-Wl,--strip-all",
                "-Wl,-z,stack-size=16384",
                "-Wl,--export-memory",
                "-Wl,--export=init",
                "-Wl,--export=staging",
                "-Wl,--export=inflate_raw",
                "-Wl,--export=written",
                "-Wl,--export=reset",
                "-I",
                &z_s,
                &inf_s,
            ];
            for f in &z_files {
                args.push(f);
            }
            args.push("-o");
            args.push(&out_s);

            run_zig_cc(zig, &args, "js5-inflate.wasm")
        },
    )
}

/// NESSIE's Whirlpool 3.0 reference code behind a begin/update/finish adapter over a 16 KB input
/// window (`std/csrc/js5-whirlpool`).
fn build_js5_whirlpool(zig: &Path, csrc_dir: &Path, out_wasm: &Path) -> Result<()> {
    let adapter = csrc_dir.join("js5-whirlpool").join("adapter.c");
    if !adapter.is_file() {
        return Ok(());
    }
    let out_file = out_wasm.join("js5-whirlpool.wasm");
    cached_wasm(
        zig,
        csrc_dir,
        "js5-whirlpool",
        &["js5-whirlpool"],
        &[],
        &out_file,
        || {
            let obj = out_wasm.join(".js5-whirlpool.o");
            let adapter_s = adapter.to_string_lossy();
            let obj_s = obj.to_string_lossy();
            let out_s = out_file.to_string_lossy();
            // Compiled against wasi-libc's headers (it includes <string.h>) but linked without a libc:
            // it calls nothing that -mbulk-memory does not turn into an instruction.
            let res = (|| -> Result<()> {
                run_zig_cc(
                    zig,
                    &[
                        "-target",
                        "wasm32-wasi",
                        "-O3",
                        "-flto",
                        "-mbulk-memory",
                        "-fno-ident",
                        "-c",
                        &adapter_s,
                        "-o",
                        &obj_s,
                    ],
                    "js5-whirlpool.o",
                )?;
                run_zig_cc(
                    zig,
                    &[
                        "-target",
                        "wasm32-freestanding",
                        "-O3",
                        "-flto",
                        "-mbulk-memory",
                        "-nostdlib",
                        "-Wl,--no-entry",
                        "-Wl,--strip-all",
                        "-Wl,-z,stack-size=8192",
                        "-Wl,--export-memory",
                        "-Wl,--export=begin",
                        "-Wl,--export=update",
                        "-Wl,--export=finish",
                        &obj_s,
                        "-o",
                        &out_s,
                    ],
                    "js5-whirlpool.wasm",
                )
            })();
            let _ = std::fs::remove_file(&obj);
            res
        },
    )
}

fn locate_ffmpeg(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    if let Ok(env_ff) = std::env::var("FFMPEG") {
        let pb = PathBuf::from(env_ff);
        if pb.is_file() {
            return Some(pb);
        }
    }
    if Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return Some(PathBuf::from("ffmpeg"));
    }
    for py in ["python", "python3"] {
        if let Ok(out) = Command::new(py)
            .args([
                "-c",
                "import imageio_ffmpeg; print(imageio_ffmpeg.get_ffmpeg_exe())",
            ])
            .output()
            && out.status.success()
        {
            let pb = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
            if pb.is_file() {
                return Some(pb);
            }
        }
    }
    None
}

/// Locates the `smpl` PCM payload `(data_offset, byte_length)` inside a RIFF `sfbk` SoundFont2.
fn find_sf2_smpl_chunk(sf2: &[u8]) -> Option<(usize, usize)> {
    if sf2.len() < 12 || &sf2[0..4] != b"RIFF" || &sf2[8..12] != b"sfbk" {
        return None;
    }
    let mut off = 12usize;
    while off + 8 <= sf2.len() {
        let id = &sf2[off..off + 4];
        let len = u32::from_le_bytes(sf2[off + 4..off + 8].try_into().ok()?) as usize;
        let end = (off + 8 + len).min(sf2.len());
        if id == b"LIST" && off + 12 <= end && &sf2[off + 8..off + 12] == b"sdta" {
            let mut sub = off + 12;
            while sub + 8 <= end {
                let sid = &sf2[sub..sub + 4];
                let slen = u32::from_le_bytes(sf2[sub + 4..sub + 8].try_into().ok()?) as usize;
                let data_off = sub + 8;
                if sid == b"smpl" && data_off + slen <= sf2.len() {
                    return Some((data_off, slen));
                }
                sub = data_off + slen + (slen & 1);
            }
        }
        off = off + 8 + len + (len & 1);
    }
    None
}

/// Packs a `.sf2` SoundFont into the compact `LSF2` format:
/// 24-byte header + raw-deflated `(prefix || suffix)` + 48 kHz mono 96 kbps Ogg/Opus `smpl` PCM.
/// Caches the packed blob in the OS temp directory keyed by size + mtime so repeated decompiles
/// do not re-run `ffmpeg`.
fn pack_sf2_opus(sf2_path: &Path, explicit_ffmpeg: Option<&str>) -> Result<Vec<u8>> {
    let meta = std::fs::metadata(sf2_path)?;
    let mtime_secs = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0u64, |d| d.as_secs());
    let stem = sf2_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("sf2")
        .replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    let cache_dir = std::env::temp_dir().join("lazarus-sf2-cache");
    let cache_file = cache_dir.join(format!("{stem}_{}_{}_opus96.lsf2", meta.len(), mtime_secs));
    if let Ok(cached) = std::fs::read(&cache_file)
        && cached.len() >= 24
        && &cached[0..4] == b"LSF2"
    {
        return Ok(cached);
    }

    let Some(ffmpeg) = locate_ffmpeg(explicit_ffmpeg) else {
        return Err(crate::EmitError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "could not locate `ffmpeg` to Opus-encode `--soundfont` (install `ffmpeg` on PATH, \
             set `FFMPEG`, or pass `--ffmpeg <path>`)",
        )));
    };

    let sf2 = std::fs::read(sf2_path)?;
    let Some((smpl_off, smpl_len)) = find_sf2_smpl_chunk(&sf2) else {
        return Err(crate::EmitError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "{} is not a valid SF2 SoundFont (missing LIST(sdta)/smpl)",
                sf2_path.display()
            ),
        )));
    };

    // 1. Raw-deflate SF2 metadata (prefix + suffix around `smpl` payload)
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&sf2[..smpl_off])?;
    enc.write_all(&sf2[smpl_off + smpl_len..])?;
    let meta_deflate = enc.finish()?;

    // 2. Encode `smpl` 16-bit LE mono PCM as 48 kHz mono 96 kbps Ogg/Opus via `ffmpeg`
    std::fs::create_dir_all(&cache_dir)?;
    let pid = std::process::id();
    let pcm_tmp = cache_dir.join(format!(".{stem}_{pid}.s16le"));
    let ogg_tmp = cache_dir.join(format!(".{stem}_{pid}.ogg"));
    std::fs::write(&pcm_tmp, &sf2[smpl_off..smpl_off + smpl_len])?;

    let status = Command::new(&ffmpeg)
        .args(["-y", "-hide_banner", "-loglevel", "error"])
        .args(["-f", "s16le", "-ar", "48000", "-ac", "1", "-i"])
        .arg(&pcm_tmp)
        .args([
            "-c:a",
            "libopus",
            "-b:a",
            "96k",
            "-vbr",
            "on",
            "-application",
            "audio",
            "-f",
            "ogg",
        ])
        .arg(&ogg_tmp)
        .output();
    let _ = std::fs::remove_file(&pcm_tmp);

    let output = status.map_err(|e| {
        crate::EmitError::Io(std::io::Error::new(
            e.kind(),
            format!(
                "failed to invoke `{}` for Opus encoding: {e}",
                ffmpeg.display()
            ),
        ))
    })?;
    if !output.status.success() {
        let _ = std::fs::remove_file(&ogg_tmp);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(crate::EmitError::Io(std::io::Error::other(format!(
            "`ffmpeg` failed while Opus-encoding {}: {stderr}",
            sf2_path.display()
        ))));
    }
    let opus_ogg = std::fs::read(&ogg_tmp)?;
    let _ = std::fs::remove_file(&ogg_tmp);

    // 3. Assemble `LSF2` container
    let mut packed = Vec::with_capacity(24 + meta_deflate.len() + opus_ogg.len());
    packed.extend_from_slice(b"LSF2");
    packed.extend_from_slice(&(sf2.len() as u32).to_le_bytes());
    packed.extend_from_slice(&(smpl_off as u32).to_le_bytes());
    packed.extend_from_slice(&(smpl_len as u32).to_le_bytes());
    packed.extend_from_slice(&(meta_deflate.len() as u32).to_le_bytes());
    packed.extend_from_slice(&(opus_ogg.len() as u32).to_le_bytes());
    packed.extend_from_slice(&meta_deflate);
    packed.extend_from_slice(&opus_ogg);

    let _ = std::fs::write(&cache_file, &packed);
    Ok(packed)
}

fn build_tinymidipcm(
    zig: &Path,
    csrc_dir: &Path,
    out_wasm: &Path,
    explicit_soundfont: Option<&str>,
    explicit_ffmpeg: Option<&str>,
) -> Result<()> {
    let dir = csrc_dir.join("tinymidipcm");
    let midi_c = dir.join("tinymidipcm.c");
    if !midi_c.is_file() {
        return Ok(());
    }
    let out_file = out_wasm.join("tinymidipcm.wasm");

    let env_sf2 = std::env::var("SOUNDFONT").ok();
    let sf2_path_opt = explicit_soundfont
        .map(PathBuf::from)
        .or_else(|| env_sf2.map(PathBuf::from))
        .filter(|p| p.is_file());

    let src_s = midi_c.to_string_lossy().into_owned();
    let out_s = out_file.to_string_lossy().into_owned();

    let mut args: Vec<String> = vec![
        "-target".into(),
        "wasm32-wasi".into(),
        "-O3".into(),
        "-flto".into(),
        "-fno-ident".into(),
        "-mexec-model=reactor".into(),
        "-Wl,--strip-all".into(),
        "-Wl,--export-memory".into(),
        "-Wl,--export=wasm_malloc".into(),
        "-Wl,--export=wasm_free".into(),
        "-Wl,--export=sf2_packed_ptr".into(),
        "-Wl,--export=sf2_packed_len".into(),
        "-Wl,--export=tsf_load_memory".into(),
        "-Wl,--export=tsf_close".into(),
        "-Wl,--export=tsf_reset".into(),
        "-Wl,--export=tsf_set_output".into(),
        "-Wl,--export=tsf_channel_set_bank_preset".into(),
        "-Wl,--export=tml_load_memory".into(),
        "-Wl,--export=tml_free".into(),
        "-Wl,--export=midi_render".into(),
    ];

    let mut cleanup_files: Vec<PathBuf> = Vec::new();
    if let Some(sf2_path) = sf2_path_opt {
        let packed = pack_sf2_opus(&sf2_path, explicit_ffmpeg)?;
        let bin_path = out_wasm.join(".sf2_packed.bin");
        let asm_path = out_wasm.join(".sf2_packed.S");
        std::fs::write(&bin_path, &packed)?;
        let bin_fwd = bin_path.to_string_lossy().replace('\\', "/");
        let asm = format!(
            ".section .rodata.sf2,\"\",@\n\
             .globl sf2_packed_data\n\
             sf2_packed_data:\n\
             .incbin \"{bin_fwd}\"\n\
             .size sf2_packed_data, {}\n",
            packed.len()
        );
        std::fs::write(&asm_path, asm)?;
        args.push(format!("-DSF2_PACKED_LEN={}", packed.len()));
        args.push(asm_path.to_string_lossy().into_owned());
        cleanup_files.push(bin_path);
        cleanup_files.push(asm_path);
    }

    args.push(src_s);
    args.push("-o".into());
    args.push(out_s);

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let res = run_zig_cc(zig, &arg_refs, "tinymidipcm.wasm");
    for f in cleanup_files {
        let _ = std::fs::remove_file(f);
    }
    res
}

fn relative_specifier(path: &str) -> bool {
    matches!(path, "." | "..") || path.starts_with("./") || path.starts_with("../")
}

fn extract_relative_specifiers(ts_source: &str) -> Vec<String> {
    let mut specs = Vec::new();
    for line in ts_source.lines() {
        let trimmed = line.trim();
        // `/// <reference path="../wgsl/wgsl.d.ts" />`
        if let Some(rest) = trimmed.strip_prefix("///") {
            if let Some(idx) = rest.find("path=") {
                let after = &rest[idx + 5..];
                if let Some(s) = extract_quoted(after)
                    && relative_specifier(&s)
                {
                    specs.push(s);
                }
            }
            continue;
        }
        // Scan for `from '...'` / `from "..."` (covers single-line and multi-line imports/exports)
        let mut cursor = trimmed;
        while let Some(pos) = cursor.find("from ") {
            let after = cursor[pos + 5..].trim_start();
            if let Some(s) = extract_quoted(after)
                && relative_specifier(&s)
            {
                specs.push(s);
            }
            cursor = &cursor[pos + 5..];
        }
        // Bare side-effect import `import './foo';`
        if let Some(after) = trimmed.strip_prefix("import ") {
            let after = after.trim_start();
            if (after.starts_with('\'') || after.starts_with('"'))
                && let Some(s) = extract_quoted(after)
                && relative_specifier(&s)
            {
                specs.push(s);
            }
        }
    }
    specs
}

fn extract_quoted(s: &str) -> Option<String> {
    let quote = s.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let rest = &s[1..];
    let end = rest.find(quote)?;
    Some(rest[..end].to_string())
}

fn resolve_runtime_module(rt_src: &Path, from_dir: &Path, spec: &str) -> Option<String> {
    let joined = normalize_rel_path(&from_dir.join(spec))?;
    // 1. Exact file (e.g. `../wgsl/sharpScale.wgsl` or `../wgsl/wgsl.d.ts`)
    if rt_src.join(&joined).is_file() {
        return Some(joined);
    }
    // 2. `.ts` module
    let with_ts = format!("{joined}.ts");
    if rt_src.join(&with_ts).is_file() {
        return Some(with_ts);
    }
    // 3. Directory barrel `index.ts`
    let with_index = if joined.is_empty() {
        "index.ts".to_owned()
    } else {
        format!("{joined}/index.ts")
    };
    if rt_src.join(&with_index).is_file() {
        return Some(with_index);
    }
    None
}

fn normalize_rel_path(path: &Path) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(os) => {
                parts.push(os.to_string_lossy().into_owned());
            }
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_directory_only_imports_when_vendoring_runtime_modules() {
        let rt_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../std/src");
        let imports = extract_relative_specifiers(
            "import { ObjectOps } from '.';\nimport { ensureWebGpuDevice } from '..';",
        );
        assert_eq!(imports, [".", ".."]);
        for (from, spec, expected) in [
            ("jvm", ".", "jvm/index.ts"),
            ("gpu/gl", "..", "gpu/index.ts"),
            ("jvm", "..", "index.ts"),
        ] {
            assert_eq!(
                resolve_runtime_module(&rt_src, Path::new(from), spec).as_deref(),
                Some(expected),
            );
        }
    }
}
