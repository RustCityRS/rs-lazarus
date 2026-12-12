use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use lazarus_classfile::load_archive;
use lazarus_hierarchy::{AuditReport, audit_archive, summarize_corpus};
use lazarus_mapping::{MappingSet, NameResolver};
use lazarus_ts::{
    EmitOptions, analyze_project_statics, discover_applet_parameters, emit_project,
    splash_image_filename,
};

#[derive(Parser)]
#[command(
    name = "lazarus",
    version,
    about = "RS2 JVM-bytecode-to-TypeScript decompiler, runtime overlay engine, and remapper"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Audit one or more RS2 client JAR/class files for bytecode features and JDK/native API usage
    Audit {
        /// Paths to `.jar`, `.zip`, or `.class` files
        #[arg(required = true)]
        inputs: Vec<PathBuf>,

        /// Output full machine-readable JSON instead of human-readable summary
        #[arg(long)]
        json: bool,

        /// Print the full sorted list of referenced external methods and fields
        #[arg(long)]
        show_apis: bool,
    },

    /// Decompile an RS2 client JAR into a strict TypeScript project
    Decompile {
        /// Path to the input `.jar` or `.class` file
        input: PathBuf,

        /// Output directory for the generated TypeScript project
        #[arg(short, long)]
        out: PathBuf,

        /// Optional parent/loader `.jar` whose binary-compatible shared classes (e.g. signed Signlink)
        /// override stub versions in the main `.jar`
        #[arg(long)]
        overlay: Option<PathBuf>,

        /// Optional mapping file (.tsv)
        #[arg(short, long)]
        mapping: Option<PathBuf>,

        /// Original launcher config (default: jav_config.ws beside the input JAR, if present)
        #[arg(long)]
        jav_config: Option<PathBuf>,

        /// Optional game label for titles and notices (e.g. `osrs`, `rs2`, `rs2/beta`, `rs3`;
        /// inferred from the path when omitted)
        #[arg(long)]
        game: Option<String>,

        /// Optional revision label for provenance comments (e.g. `225`, `647`)
        #[arg(long)]
        rev: Option<String>,

        /// Relative path from output directory to `std/` (default: `../../std`)
        #[arg(long, alias = "runtime-path")]
        std_path: Option<String>,

        /// When the client was built (`YYYY-MM-DD`), for the generated files' notice (default: the
        /// date of the jar's newest entry)
        #[arg(long)]
        built: Option<String>,

        /// Optional URL where the client's associated cache can be downloaded, linked in the
        /// generated README (default: `cache.txt` beside the input JAR, if present)
        #[arg(long)]
        cache_url: Option<String>,

        /// Disable automatic static-member unscrambling/clustering on scattered JARs
        #[arg(long)]
        no_unscatter: bool,

        /// Bundle `dist/client.js` from the TypeScript as it is, instead of compiling it to
        /// WasmGC
        #[arg(long)]
        typescript: bool,

        /// With `--typescript`: keep Java's primitive types (`int`, `long`, `float`, ...) in the
        /// TypeScript in place of `number` and `bigint`, so it can be compiled to WasmGC later
        #[arg(long, requires = "typescript")]
        java_types: bool,

        /// Path to the `zig` compiler used to build WASM kernels from `std/csrc/`
        #[arg(long)]
        zig: Option<String>,

        /// Optional `.sf2` SoundFont to Opus-encode and bake directly into `tinymidipcm.wasm`
        #[arg(long)]
        soundfont: Option<String>,

        /// Optional path to `ffmpeg` for Opus-encoding `--soundfont`
        #[arg(long)]
        ffmpeg: Option<String>,
    },

    /// Generate a skeleton mapping file (.tsv) with Fernflower names and the applet parameters
    InitMapping {
        /// Path to the input `.jar` file
        input: PathBuf,

        /// Output `.tsv` file path
        #[arg(short, long)]
        out: PathBuf,

        /// Original launcher config (default: jav_config.ws beside the input JAR, if present)
        #[arg(long)]
        jav_config: Option<PathBuf>,
    },

    /// Dry-run static-member affinity analysis to inspect scattered statics and recovered owners
    AnalyzeStatics {
        /// Path to the input `.jar` or `.class` file
        input: PathBuf,

        /// Optional parent/loader `.jar` overlay
        #[arg(long)]
        overlay: Option<PathBuf>,

        /// Optional mapping file (.tsv) for readable class/member names in output
        #[arg(short, long)]
        mapping: Option<PathBuf>,

        /// Print individual recovered relocations (up to --limit)
        #[arg(long)]
        verbose: bool,

        /// Maximum number of individual relocations to print with --verbose (default: 40)
        #[arg(long, default_value_t = 40)]
        limit: usize,
    },
}

fn main() -> ExitCode {
    // Windows defaults to a tiny 1 MB main-thread stack; use a 16 MB stack so deep ASTs
    // (e.g. 500-block RS2 packet parsers) never overflow in unoptimized debug builds.
    let builder = std::thread::Builder::new()
        .name("lazarus-main".to_string())
        .stack_size(16 * 1024 * 1024);
    let handle = builder.spawn(|| {
        let cli = Cli::parse();
        match cli.command {
            Commands::Audit {
                inputs,
                json,
                show_apis,
            } => run_audit(inputs, json, show_apis),
            Commands::Decompile {
                input,
                out,
                overlay,
                mapping,
                jav_config,
                game,
                rev,
                std_path,
                built,
                cache_url,
                no_unscatter,
                typescript,
                java_types,
                zig,
                soundfont,
                ffmpeg,
            } => run_decompile(
                input,
                out,
                overlay,
                mapping,
                jav_config,
                game,
                rev,
                std_path,
                built,
                cache_url,
                no_unscatter,
                java_types || !typescript,
                !typescript,
                zig,
                soundfont,
                ffmpeg,
            ),
            Commands::InitMapping {
                input,
                out,
                jav_config,
            } => run_init_mapping(input, out, jav_config),
            Commands::AnalyzeStatics {
                input,
                overlay,
                mapping,
                verbose,
                limit,
            } => run_analyze_statics(input, overlay, mapping, verbose, limit),
        }
    });
    match handle {
        Ok(h) => h.join().unwrap_or(ExitCode::FAILURE),
        Err(e) => {
            eprintln!("error: failed to spawn worker thread: {e}");
            ExitCode::FAILURE
        }
    }
}

fn collect_referenced_members(
    cf: &lazarus_classfile::ClassFile,
    field_refs: &mut std::collections::HashSet<(String, String, String)>,
    method_refs: &mut std::collections::HashSet<(String, String, String)>,
    class_refs: &mut std::collections::HashSet<String>,
) {
    use lazarus_classfile::{ConstantPoolEntry, class_name_from_type_entry};
    for entry in &cf.constant_pool.entries {
        match entry {
            ConstantPoolEntry::Class { name_index } => {
                if let Ok(raw) = cf.constant_pool.utf8(*name_index)
                    && let Some(cls) = class_name_from_type_entry(raw)
                {
                    class_refs.insert(cls.to_string());
                }
            }
            ConstantPoolEntry::Fieldref {
                class_index,
                name_and_type_index,
            } => {
                if let Ok(owner) = cf.constant_pool.class_name(*class_index)
                    && let Ok((name, desc)) = cf.constant_pool.name_and_type(*name_and_type_index)
                {
                    field_refs.insert((owner.to_string(), name.to_string(), desc.to_string()));
                }
            }
            ConstantPoolEntry::Methodref {
                class_index,
                name_and_type_index,
            }
            | ConstantPoolEntry::InterfaceMethodref {
                class_index,
                name_and_type_index,
            } => {
                if let Ok(owner) = cf.constant_pool.class_name(*class_index)
                    && let Ok((name, desc)) = cf.constant_pool.name_and_type(*name_and_type_index)
                {
                    method_refs.insert((owner.to_string(), name.to_string(), desc.to_string()));
                }
            }
            _ => {}
        }
    }
}

fn rewrite_descriptor(desc: &str, renames: &std::collections::HashMap<String, String>) -> String {
    let mut out = String::with_capacity(desc.len());
    let bytes = desc.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'L' {
            if let Some(semi) = desc[i + 1..].find(';') {
                let cls = &desc[i + 1..i + 1 + semi];
                out.push('L');
                if let Some(new_cls) = renames.get(cls) {
                    out.push_str(new_cls);
                } else {
                    out.push_str(cls);
                }
                out.push(';');
                i += semi + 2;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn rewrite_class_type_name(
    raw: &str,
    renames: &std::collections::HashMap<String, String>,
) -> String {
    if raw.starts_with('[') {
        rewrite_descriptor(raw, renames)
    } else if let Some(new_cls) = renames.get(raw) {
        new_cls.clone()
    } else {
        raw.to_string()
    }
}

fn rewrite_classfile_names(
    cf: &mut lazarus_classfile::ClassFile,
    renames: &std::collections::HashMap<String, String>,
) {
    use lazarus_classfile::ConstantPoolEntry;
    if renames.is_empty() {
        return;
    }
    if let Some(n) = renames.get(&cf.this_class) {
        cf.this_class = n.clone();
    }
    if let Some(sup) = &mut cf.super_class
        && let Some(n) = renames.get(sup.as_str())
    {
        *sup = n.clone();
    }
    for iface in &mut cf.interfaces {
        if let Some(n) = renames.get(iface.as_str()) {
            *iface = n.clone();
        }
    }
    for f in &mut cf.fields {
        f.descriptor = rewrite_descriptor(&f.descriptor, renames);
    }
    for m in &mut cf.methods {
        m.descriptor = rewrite_descriptor(&m.descriptor, renames);
        if let Some(code) = &mut m.code {
            for ex in &mut code.exception_table {
                if let Some(ct) = &mut ex.catch_type
                    && let Some(n) = renames.get(ct.as_str())
                {
                    *ct = n.clone();
                }
            }
        }
    }

    // Append new Utf8 entries instead of mutating shared slots in place (a single Utf8 slot
    // like `"f"` can be shared by both `Class("f")` and `NameAndType(name="f", ...)`!).
    let binary_renames: std::collections::HashMap<String, String> = renames
        .iter()
        .map(|(k, v)| (k.replace('/', "."), v.replace('/', ".")))
        .collect();

    let mut updates_class: Vec<(usize, String)> = Vec::new();
    let mut updates_desc: Vec<(usize, String)> = Vec::new();
    let mut updates_str: Vec<(usize, String)> = Vec::new();

    for (idx, entry) in cf.constant_pool.entries.iter().enumerate() {
        match entry {
            ConstantPoolEntry::Class { name_index } => {
                if let Ok(s) = cf.constant_pool.utf8(*name_index) {
                    let rewritten = rewrite_class_type_name(s, renames);
                    if rewritten != s {
                        updates_class.push((idx, rewritten));
                    }
                }
            }
            ConstantPoolEntry::NameAndType {
                descriptor_index, ..
            }
            | ConstantPoolEntry::MethodType { descriptor_index } => {
                if let Ok(s) = cf.constant_pool.utf8(*descriptor_index) {
                    let rewritten = rewrite_descriptor(s, renames);
                    if rewritten != s {
                        updates_desc.push((idx, rewritten));
                    }
                }
            }
            ConstantPoolEntry::String { string_index } => {
                if let Ok(s) = cf.constant_pool.utf8(*string_index)
                    && let Some(new_bin) = binary_renames.get(s)
                {
                    updates_str.push((idx, new_bin.clone()));
                }
            }
            _ => {}
        }
    }

    for (entry_idx, new_s) in updates_class {
        let new_utf8 = cf.constant_pool.entries.len() as u16;
        cf.constant_pool
            .entries
            .push(ConstantPoolEntry::Utf8(new_s));
        if let ConstantPoolEntry::Class { name_index } = &mut cf.constant_pool.entries[entry_idx] {
            *name_index = new_utf8;
        }
    }
    for (entry_idx, new_s) in updates_desc {
        let new_utf8 = cf.constant_pool.entries.len() as u16;
        cf.constant_pool
            .entries
            .push(ConstantPoolEntry::Utf8(new_s));
        match &mut cf.constant_pool.entries[entry_idx] {
            ConstantPoolEntry::NameAndType {
                descriptor_index, ..
            }
            | ConstantPoolEntry::MethodType { descriptor_index } => {
                *descriptor_index = new_utf8;
            }
            _ => {}
        }
    }
    for (entry_idx, new_s) in updates_str {
        let new_utf8 = cf.constant_pool.entries.len() as u16;
        cf.constant_pool
            .entries
            .push(ConstantPoolEntry::Utf8(new_s));
        if let ConstantPoolEntry::String { string_index } = &mut cf.constant_pool.entries[entry_idx]
        {
            *string_index = new_utf8;
        }
    }
}

fn apply_overlay_archive(
    base_classes: &mut Vec<lazarus_classfile::ClassFile>,
    overlay_classes: Vec<lazarus_classfile::ClassFile>,
) -> (Vec<String>, Vec<String>) {
    use std::collections::{HashMap, HashSet};

    let ov_map: HashMap<String, lazarus_classfile::ClassFile> = overlay_classes
        .into_iter()
        .map(|c| (c.this_class.clone(), c))
        .collect();
    let base_map: HashMap<String, usize> = base_classes
        .iter()
        .enumerate()
        .map(|(i, c)| (c.this_class.clone(), i))
        .collect();

    // Candidate shared classes: same name + matching superclass, interfaces, and interface flag
    let mut shared: HashSet<String> = base_classes
        .iter()
        .filter(|bc| {
            ov_map.get(&bc.this_class).is_some_and(|oc| {
                bc.super_class == oc.super_class
                    && bc.interfaces == oc.interfaces
                    && bc.access_flags.is_interface() == oc.access_flags.is_interface()
            })
        })
        .map(|bc| bc.this_class.clone())
        .collect();

    // Fixed-point shrink: every field/method on `c in shared` referenced by any class in `base \ shared`
    // MUST exist in `overlay[c]`.
    loop {
        let mut ext_fields = HashSet::new();
        let mut ext_methods = HashSet::new();
        let mut ext_classes = HashSet::new();
        for bc in base_classes.iter() {
            if !shared.contains(&bc.this_class) {
                collect_referenced_members(bc, &mut ext_fields, &mut ext_methods, &mut ext_classes);
            }
        }
        let mut dropped = Vec::new();
        for name in &shared {
            let oc = &ov_map[name];
            let oc_fields: HashSet<(&str, &str)> = oc
                .fields
                .iter()
                .map(|f| (f.name.as_str(), f.descriptor.as_str()))
                .collect();
            let oc_methods: HashSet<(&str, &str)> = oc
                .methods
                .iter()
                .map(|m| (m.name.as_str(), m.descriptor.as_str()))
                .collect();
            let fields_ok = ext_fields
                .iter()
                .filter(|(owner, _, _)| owner == name)
                .all(|(_, n, d)| oc_fields.contains(&(n.as_str(), d.as_str())));
            let methods_ok = ext_methods
                .iter()
                .filter(|(owner, _, _)| owner == name)
                .all(|(_, n, d)| oc_methods.contains(&(n.as_str(), d.as_str())));
            if !fields_ok || !methods_ok {
                dropped.push(name.clone());
            }
        }
        if dropped.is_empty() {
            break;
        }
        for d in dropped {
            shared.remove(&d);
        }
    }

    // Transitively collect private helper classes in `overlay \ shared` referenced by `shared`
    let mut helpers: HashSet<String> = HashSet::new();
    let mut worklist: Vec<String> = shared.iter().cloned().collect();
    while let Some(name) = worklist.pop() {
        let Some(oc) = ov_map.get(&name) else {
            continue;
        };
        let mut f = HashSet::new();
        let mut m = HashSet::new();
        let mut c = HashSet::new();
        collect_referenced_members(oc, &mut f, &mut m, &mut c);
        for target in c {
            if !shared.contains(&target)
                && ov_map.contains_key(&target)
                && helpers.insert(target.clone())
            {
                worklist.push(target);
            }
        }
    }

    // Rename private overlay helper classes under `$overlay/` so they never collide with `base`
    let helper_renames: HashMap<String, String> = helpers
        .iter()
        .map(|h| (h.clone(), format!("overlay/{h}")))
        .collect();

    let mut replaced_names: Vec<String> = shared.iter().cloned().collect();
    replaced_names.sort();
    for name in &replaced_names {
        let mut oc = ov_map[name].clone();
        rewrite_classfile_names(&mut oc, &helper_renames);
        let idx = base_map[name];
        base_classes[idx] = oc;
    }

    let mut added_helpers: Vec<String> = helpers.into_iter().collect();
    added_helpers.sort();
    for h in &added_helpers {
        let mut hc = ov_map[h].clone();
        rewrite_classfile_names(&mut hc, &helper_renames);
        base_classes.push(hc);
    }

    (replaced_names, added_helpers)
}

fn read_jav_config(input: &Path, explicit: Option<PathBuf>) -> Result<Option<Vec<u8>>, ExitCode> {
    let required = explicit.is_some();
    let path = explicit.unwrap_or_else(|| input.with_file_name("jav_config.ws"));
    match std::fs::read(&path) {
        Ok(bytes) => {
            println!("Using applet configuration from {}", path.display());
            Ok(Some(bytes))
        }
        Err(err) if !required && err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => {
            eprintln!("error reading {}: {err}", path.display());
            Err(ExitCode::FAILURE)
        }
    }
}

fn read_splash_image(
    input: &Path,
    jav_config_path: Option<&Path>,
    jav_config: Option<&[u8]>,
) -> Result<Option<(String, Vec<u8>)>, ExitCode> {
    let Some(filename) = jav_config.and_then(splash_image_filename) else {
        return Ok(None);
    };
    let mut candidates = Vec::with_capacity(2);
    if let Some(cfg) = jav_config_path {
        candidates.push(cfg.with_file_name(&filename));
    }
    let beside_jar = input.with_file_name(&filename);
    if !candidates.contains(&beside_jar) {
        candidates.push(beside_jar);
    }
    for path in candidates {
        match std::fs::read(&path) {
            Ok(bytes) => {
                println!("Using splash image from {}", path.display());
                return Ok(Some((filename, bytes)));
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                eprintln!("error reading {}: {err}", path.display());
                return Err(ExitCode::FAILURE);
            }
        }
    }
    Ok(None)
}

fn read_cache_url(input: &Path, explicit: Option<String>) -> Result<Option<String>, ExitCode> {
    if let Some(url) = explicit {
        let trimmed = url.trim();
        return Ok((!trimmed.is_empty()).then(|| trimmed.to_string()));
    }
    let path = input.with_file_name("cache.txt");
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let url = text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty() && !line.starts_with('#'))
                .map(str::to_string);
            if url.is_some() {
                println!("Using cache URL from {}", path.display());
            }
            Ok(url)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => {
            eprintln!("error reading {}: {err}", path.display());
            Err(ExitCode::FAILURE)
        }
    }
}

/// Where a mapping file sits below the repository's `clients/` folder (`clients/rs2/742/mapping.tsv`),
/// which the generated files' notice names so a reader knows where to send a fix.
fn repository_mapping_path(path: &Path) -> Option<String> {
    let full = path.canonicalize().ok()?;
    let parts: Vec<String> = full
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    let at = parts.iter().rposition(|part| part == "clients")?;
    (at + 1 < parts.len()).then(|| parts[at..].join("/"))
}

/// Add loose classpath entries from a revision's resource/ directory under their JAR names.
fn read_resource_directory(
    dir: &Path,
    prefix: &str,
    resources: &mut std::collections::BTreeMap<String, Vec<u8>>,
) -> std::io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if kind.is_dir() {
            read_resource_directory(&entry.path(), &format!("{name}/"), resources)?;
        } else if kind.is_file() {
            resources.insert(name, std::fs::read(entry.path())?);
        }
    }
    Ok(())
}

/// Infer a shorthand game label (`osrs`, `rs2`, `rs2/beta`, `rs3`, ...) from a `clients/` or `out/` path.
fn game_label_from_path(path: &Path) -> Option<String> {
    let full = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let parts: Vec<String> = full
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    for root in ["clients", "out"] {
        let Some(at) = parts.iter().rposition(|p| p.eq_ignore_ascii_case(root)) else {
            continue;
        };
        let Some(game) = parts.get(at + 1) else {
            continue;
        };
        let lower = game.to_ascii_lowercase();
        if matches!(lower.as_str(), "osrs" | "rs1" | "rs2" | "rs3" | "rsc") {
            let beta = parts
                .get(at + 2)
                .is_some_and(|s| s.eq_ignore_ascii_case("beta"));
            return Some(if beta { format!("{lower}/beta") } else { lower });
        }
        if lower == "beta" {
            return Some("rs2/beta".to_string());
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn run_decompile(
    input: PathBuf,
    out: PathBuf,
    overlay_path: Option<PathBuf>,
    mapping_path: Option<PathBuf>,
    jav_config_path: Option<PathBuf>,
    game: Option<String>,
    rev: Option<String>,
    std_path: Option<String>,
    built: Option<String>,
    cache_url: Option<String>,
    no_unscatter: bool,
    java_types: bool,
    wasm: bool,
    zig_path: Option<String>,
    soundfont_path: Option<String>,
    ffmpeg_path: Option<String>,
) -> ExitCode {
    let started = Instant::now();
    let mut archive = match load_archive(&input) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("error loading {}: {err}", input.display());
            return ExitCode::FAILURE;
        }
    };

    if let Some(ov_path) = &overlay_path {
        let overlay = match load_archive(ov_path) {
            Ok(a) => a,
            Err(err) => {
                eprintln!("error loading overlay {}: {err}", ov_path.display());
                return ExitCode::FAILURE;
            }
        };
        let (replaced, helpers) = apply_overlay_archive(&mut archive.classes, overlay.classes);
        if !replaced.is_empty() {
            println!(
                "Overlay {} replaced {} shared classes ({}) + {} private helpers ({})",
                ov_path.display(),
                replaced.len(),
                replaced.join(", "),
                helpers.len(),
                helpers.join(", ")
            );
        }
    }

    // builds 600 to 647: the socket reader thread can stall on an empty buffer
    match lazarus_classfile::fix_socket_reader_stall(&mut archive.classes) {
        Ok(Some(fix)) => println!(
            "Fixed the socket reader stall: {}.run()V at {} ({} -> {})",
            fix.class, fix.pc, fix.from, fix.to
        ),
        Ok(None) => {}
        Err(err) => eprintln!("warning: socket reader left as it is: {err}"),
    }

    let game_label = game
        .or_else(|| mapping_path.as_deref().and_then(game_label_from_path))
        .or_else(|| game_label_from_path(&input))
        .or_else(|| game_label_from_path(&out));
    let mapping_repo_path = mapping_path.as_deref().and_then(repository_mapping_path);
    let mappings = match mapping_path {
        Some(p) => match std::fs::read_to_string(&p) {
            Ok(text) => match MappingSet::parse_tsv(&text) {
                Ok(m) => m,
                Err(err) => {
                    eprintln!("error parsing mapping {}: {err}", p.display());
                    return ExitCode::FAILURE;
                }
            },
            Err(err) => {
                eprintln!("error reading mapping {}: {err}", p.display());
                return ExitCode::FAILURE;
            }
        },
        None => MappingSet::empty(),
    };

    let jav_config = match read_jav_config(&input, jav_config_path.clone()) {
        Ok(config) => config,
        Err(code) => return code,
    };
    let splash_image =
        match read_splash_image(&input, jav_config_path.as_deref(), jav_config.as_deref()) {
            Ok(image) => image,
            Err(code) => return code,
        };
    let cache_url = match read_cache_url(&input, cache_url) {
        Ok(url) => url,
        Err(code) => return code,
    };
    let mut resources = std::collections::BTreeMap::new();
    for path in std::iter::once(&input).chain(overlay_path.iter()) {
        match lazarus_classfile::archive::classpath_resources(path) {
            Ok(entries) => resources.extend(entries),
            Err(err) => {
                eprintln!("error reading resources in {}: {err}", path.display());
                return ExitCode::FAILURE;
            }
        }
    }
    let resource_dir = input.with_file_name("resource");
    if resource_dir.is_dir() {
        if let Err(err) = read_resource_directory(&resource_dir, "", &mut resources) {
            eprintln!("error reading {}: {err}", resource_dir.display());
            return ExitCode::FAILURE;
        }
    }
    let options = EmitOptions {
        resources,
        game_label,
        revision_label: rev,
        mapping_path: mapping_repo_path,
        runtime_package: "@lazarus/rt".to_string(),
        runtime_local_path: std_path,
        unscatter_statics: if no_unscatter { Some(false) } else { None },
        zig_path,
        soundfont_path,
        ffmpeg_path,
        jav_config,
        splash_image,
        client_built: built.or_else(|| archive.built.clone()),
        cache_url,
        java_types,
        wasm,
    };

    match emit_project(&archive.classes, &mappings, &out, &options) {
        Ok(summary) => {
            let elapsed = started.elapsed();
            println!(
                "Decompiled {} -> {} in {:.2?}",
                input.display(),
                out.display(),
                elapsed
            );
            println!(
                "  Classes: {} | Methods: {} (structured: {}, dispatch: {}, async: {})",
                summary.classes_emitted,
                summary.methods_emitted,
                summary.structured_methods,
                summary.dispatch_methods,
                summary.async_methods
            );
            if summary.statics_methods_relocated > 0 || summary.statics_fields_relocated > 0 {
                println!(
                    "  Unscattered statics: {} methods, {} fields ({} synthetic StaticGroup/Statics classes)",
                    summary.statics_methods_relocated,
                    summary.statics_fields_relocated,
                    summary.static_groups_created
                );
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("decompile error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_analyze_statics(
    input: PathBuf,
    overlay_path: Option<PathBuf>,
    mapping_path: Option<PathBuf>,
    verbose: bool,
    limit: usize,
) -> ExitCode {
    let started = Instant::now();
    let mut archive = match load_archive(&input) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("error loading {}: {err}", input.display());
            return ExitCode::FAILURE;
        }
    };
    if let Some(ov_path) = overlay_path {
        let overlay = match load_archive(&ov_path) {
            Ok(a) => a,
            Err(err) => {
                eprintln!("error loading overlay {}: {err}", ov_path.display());
                return ExitCode::FAILURE;
            }
        };
        let _ = apply_overlay_archive(&mut archive.classes, overlay.classes);
    }
    let mappings = match mapping_path {
        Some(p) => match std::fs::read_to_string(&p) {
            Ok(text) => match MappingSet::parse_tsv(&text) {
                Ok(m) => m,
                Err(err) => {
                    eprintln!("error parsing mapping {}: {err}", p.display());
                    return ExitCode::FAILURE;
                }
            },
            Err(err) => {
                eprintln!("error reading mapping {}: {err}", p.display());
                return ExitCode::FAILURE;
            }
        },
        None => MappingSet::empty(),
    };

    match analyze_project_statics(&archive.classes, &mappings) {
        Ok((report, resolver)) => {
            let reloc_methods = report.relocations.iter().filter(|r| r.is_method).count();
            let reloc_fields = report.relocations.iter().filter(|r| !r.is_method).count();
            let cls_label = |obf: &str| -> String {
                resolver
                    .classes
                    .get(obf)
                    .map(|c| format!("{} ({})", c.ts_name, obf))
                    .unwrap_or_else(|| obf.to_string())
            };
            println!(
                "=== Static Affinity Analysis: {} ({:.2?}, {} iterations) ===",
                input.display(),
                started.elapsed(),
                report.iterations
            );
            println!(
                "  Static methods : {:>4} total | {:>4} locked | {:>4} foreign-host | {:>4} relocated | {:>4} unresolved-foreign",
                report.total_static_methods,
                report.locked_methods,
                report.foreign_host_methods,
                reloc_methods,
                report.unresolved_foreign_methods
            );
            println!(
                "  Static fields  : {:>4} total | {:>4} locked | {:>4} foreign-host | {:>4} relocated | {:>4} unresolved-foreign",
                report.total_static_fields,
                report.locked_fields,
                report.foreign_host_fields,
                reloc_fields,
                report.unresolved_foreign_fields
            );
            if !report.counts_by_rule.is_empty() {
                println!("  By rule:");
                for (rule, count) in &report.counts_by_rule {
                    println!("    {:<20} : {}", rule.label(), count);
                }
            }
            if !report.universal_types.is_empty() {
                let ulist: Vec<String> = report
                    .universal_types
                    .iter()
                    .map(|c| cls_label(c))
                    .collect();
                println!("  Universal types ({}): {}", ulist.len(), ulist.join(", "));
            }
            if !report.clusters.is_empty() {
                println!(
                    "  Clustered unresolved globals into {} synthetic classes:",
                    report.clusters.len()
                );
                for (name, m, f) in report.clusters.iter().take(20) {
                    println!("    {:<20} : {:>3} methods, {:>4} fields", name, m, f);
                }
                if report.clusters.len() > 20 {
                    println!("    ... and {} more", report.clusters.len() - 20);
                }
            }
            if verbose && !report.relocations.is_empty() {
                // Also show top destination classes by relocated count
                let mut by_dst: std::collections::BTreeMap<&str, (usize, usize)> =
                    std::collections::BTreeMap::new();
                for r in &report.relocations {
                    let e = by_dst.entry(r.dst_owner.as_str()).or_default();
                    if r.is_method {
                        e.0 += 1;
                    } else {
                        e.1 += 1;
                    }
                }
                let mut top: Vec<(&str, usize, usize)> =
                    by_dst.into_iter().map(|(k, (m, f))| (k, m, f)).collect();
                top.sort_by(|a, b| (b.1 + b.2).cmp(&(a.1 + a.2)));
                println!("  Top destination classes:");
                for (dst, m, f) in top.iter().take(15) {
                    println!(
                        "    {:<32} : +{:>3} methods, +{:>3} fields",
                        cls_label(dst),
                        m,
                        f
                    );
                }
                println!(
                    "  Sample relocations (showing {} of {}):",
                    limit.min(report.relocations.len()),
                    report.relocations.len()
                );
                for r in report.relocations.iter().take(limit) {
                    let kind = if r.is_method { "M" } else { "F" };
                    println!(
                        "    [{}] {:<18} {}.{} -> {}",
                        kind,
                        r.rule.label(),
                        cls_label(&r.src_owner),
                        r.name,
                        cls_label(&r.dst_owner)
                    );
                }
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("analyze-statics error: {err}");
            ExitCode::FAILURE
        }
    }
}

fn run_init_mapping(input: PathBuf, out: PathBuf, jav_config_path: Option<PathBuf>) -> ExitCode {
    let archive = match load_archive(&input) {
        Ok(a) => a,
        Err(err) => {
            eprintln!("error loading {}: {err}", input.display());
            return ExitCode::FAILURE;
        }
    };
    let resolver = NameResolver::build(&archive.classes, &MappingSet::empty());
    let mut skeleton = resolver.export_skeleton(&archive.classes);
    let jav_config = match read_jav_config(&input, jav_config_path) {
        Ok(config) => config,
        Err(code) => return code,
    };
    skeleton.applet = match discover_applet_parameters(&archive.classes, jav_config.as_deref()) {
        Ok(params) => params,
        Err(err) => {
            eprintln!(
                "error reading applet parameters from {}: {err}",
                input.display()
            );
            return ExitCode::FAILURE;
        }
    };
    let tsv = skeleton.to_tsv();
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        if let Err(err) = std::fs::create_dir_all(parent) {
            eprintln!("error creating parent directory: {err}");
            return ExitCode::FAILURE;
        }
    }
    match std::fs::write(&out, tsv) {
        Ok(()) => {
            println!(
                "Wrote mapping skeleton ({} classes) to {}",
                skeleton.classes.len(),
                out.display()
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error writing {}: {err}", out.display());
            ExitCode::FAILURE
        }
    }
}

fn run_audit(inputs: Vec<PathBuf>, json: bool, show_apis: bool) -> ExitCode {
    let mut reports = Vec::with_capacity(inputs.len());
    for path in &inputs {
        match load_archive(path) {
            Ok(archive) => reports.push(audit_archive(&archive)),
            Err(err) => {
                eprintln!("error loading {}: {err}", path.display());
                return ExitCode::FAILURE;
            }
        }
    }

    if json {
        let summary = summarize_corpus(reports);
        match serde_json::to_string_pretty(&summary) {
            Ok(text) => println!("{text}"),
            Err(err) => {
                eprintln!("json serialization error: {err}");
                return ExitCode::FAILURE;
            }
        }
        return ExitCode::SUCCESS;
    }

    for report in &reports {
        print_report(report, show_apis);
    }

    if reports.len() > 1 {
        let summary = summarize_corpus(reports);
        println!(
            "================================================================================"
        );
        println!("CORPUS UNION ({} archives)", summary.archives_audited);
        println!(
            "================================================================================"
        );
        let total_ext_classes: usize = summary
            .union_external_classes_by_category
            .values()
            .map(Vec::len)
            .sum();
        println!(
            "Unique external classes: {} | External methods: {} | External fields: {}",
            total_ext_classes,
            summary.union_external_methods.len(),
            summary.union_external_fields.len()
        );
        for (cat, classes) in &summary.union_external_classes_by_category {
            println!(
                "  [{cat:<16}] ({:>3}): {}",
                classes.len(),
                classes.join(", ")
            );
        }
        if show_apis {
            println!(
                "\n--- Union External Methods ({}) ---",
                summary.union_external_methods.len()
            );
            for m in &summary.union_external_methods {
                println!("  {m}");
            }
            println!(
                "\n--- Union External Fields ({}) ---",
                summary.union_external_fields.len()
            );
            for f in &summary.union_external_fields {
                println!("  {f}");
            }
        }
    }

    ExitCode::SUCCESS
}

fn print_report(r: &AuditReport, show_apis: bool) {
    println!("================================================================================");
    println!("ARCHIVE: {}", r.archive_path);
    println!("================================================================================");
    println!(
        "Classes: {} (interfaces: {}, abstract: {}) | Fields: {} | Methods: {} (native: {}) | Insns: {}",
        r.total_classes,
        r.interfaces,
        r.abstract_classes,
        r.total_fields,
        r.total_methods,
        r.native_methods,
        r.total_instructions
    );

    let versions: Vec<String> = r
        .class_versions
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    println!("Class versions:    {}", versions.join(", "));
    println!(
        "Bytecode quirks:   jsr/ret methods={} (insns={}), invokedynamic={}, monitors={}, catch_handlers={}",
        r.jsr_ret_methods,
        r.jsr_ret_instructions,
        r.invokedynamic_instructions,
        r.monitor_instructions,
        r.exception_handlers
    );
    println!(
        "CFG & Cycles:      irreducible(normal)={}, irreducible(with_ex)={}, <clinit> classes={}, SCC cycles={} (largest={})",
        r.irreducible_cfgs_normal,
        r.irreducible_cfgs_with_ex,
        r.clinit_classes,
        r.dependency_cycles.len(),
        r.dependency_cycles.first().map_or(0, Vec::len)
    );
    println!(
        "Async & Naming:    est. async methods={}/{} ({:.1}%), JS/TS reserved identifier collisions={}",
        r.estimated_async_methods,
        r.total_methods,
        if r.total_methods == 0 {
            0.0
        } else {
            (r.estimated_async_methods as f64 / r.total_methods as f64) * 100.0
        },
        r.reserved_keyword_names
    );

    if !r.pack200_entries.is_empty() {
        println!("Pack200 entries:   {}", r.pack200_entries.join(", "));
    }
    if !r.nested_jars.is_empty() {
        println!("Nested JARs:       {}", r.nested_jars.join(", "));
    }
    if !r.native_libs.is_empty() {
        println!("Native libs:       {}", r.native_libs.join(", "));
    }
    if !r.bundled_native_engine_classes.is_empty() {
        println!(
            "Bundled native/engine classes ({}): {}",
            r.bundled_native_engine_classes.len(),
            r.bundled_native_engine_classes
                .iter()
                .take(10)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    if !r.parse_warnings.is_empty() {
        println!("PARSE WARNINGS ({}):", r.parse_warnings.len());
        for w in &r.parse_warnings {
            println!("  ! {w}");
        }
    }

    let ext_class_count: usize = r.external_classes_by_category.values().map(Vec::len).sum();
    println!(
        "External APIs:     {} classes | {} methods | {} fields | {} blocking roots",
        ext_class_count,
        r.external_methods.len(),
        r.external_fields.len(),
        r.blocking_call_sites.len()
    );
    for (cat, classes) in &r.external_classes_by_category {
        println!(
            "  [{cat:<16}] ({:>3}): {}",
            classes.len(),
            classes.join(", ")
        );
    }

    if !r.blocking_call_sites.is_empty() {
        println!("  Blocking roots:");
        for b in &r.blocking_call_sites {
            println!("    - {b}");
        }
    }

    if show_apis {
        println!("\n  External Methods ({}):", r.external_methods.len());
        for m in &r.external_methods {
            println!("    {m}");
        }
        println!("\n  External Fields ({}):", r.external_fields.len());
        for f in &r.external_fields {
            println!("    {f}");
        }
    }
    println!();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_cache_url_handles_file_override_and_missing() {
        let dir = std::env::temp_dir().join(format!("lazarus-cli-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let jar = dir.join("client.jar");

        // Missing cache.txt -> None
        assert_eq!(read_cache_url(&jar, None).unwrap(), None);

        // Explicit flag without file
        assert_eq!(
            read_cache_url(&jar, Some(" https://example.com/cache ".to_string())).unwrap(),
            Some("https://example.com/cache".to_string())
        );

        // cache.txt with comments and blank lines
        std::fs::write(
            dir.join("cache.txt"),
            "\n# comment\n  https://archive.openrs2.org/caches/runescape/241  \n",
        )
        .unwrap();
        assert_eq!(
            read_cache_url(&jar, None).unwrap(),
            Some("https://archive.openrs2.org/caches/runescape/241".to_string())
        );

        // Explicit flag overrides cache.txt; empty string suppresses it
        assert_eq!(
            read_cache_url(&jar, Some("https://example.com/override".to_string())).unwrap(),
            Some("https://example.com/override".to_string())
        );
        assert_eq!(read_cache_url(&jar, Some("   ".to_string())).unwrap(), None);

        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_splash_image_finds_local_file_from_jav_config() {
        let dir = std::env::temp_dir().join(format!("lazarus-cli-splash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let jar = dir.join("client.jar");
        let cfg = b"param=image=http://www.runescape.com/img/game/splash6.gif\n";

        // No file beside JAR -> None
        assert_eq!(read_splash_image(&jar, None, Some(cfg)).unwrap(), None);

        // File beside JAR -> Some(("splash6.gif", bytes))
        let gif = b"GIF89a...";
        std::fs::write(dir.join("splash6.gif"), gif).unwrap();
        assert_eq!(
            read_splash_image(&jar, None, Some(cfg)).unwrap(),
            Some(("splash6.gif".to_string(), gif.to_vec()))
        );

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
