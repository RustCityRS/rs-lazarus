mod address_locals;
mod applet;
mod array_fill;
mod array_reads;
mod assign;
mod bounds;
mod classpath;
mod cleanup;
#[cfg(test)]
mod clinit_tests;
mod deadcode;
mod fields;
mod generics;
mod hoist;
mod initialization;
mod int_sum;
pub mod jdk_map;
mod js5_index_store;
mod loopopt;
mod notice;
mod null_args;
mod numeric_literals;
mod scope;
mod shader_742;
mod shutdown;
mod static_null;
mod unsafe_copy;
pub mod unscatter;
pub mod vendor;
mod wasm_dump;

pub use applet::{
    discover_applet_parameters, discover_numeric_applet_parameters, sanitize_empty_numeric_params,
    splash_image_filename,
};

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;

use lazarus_cfg::{DispatchCase, StructuredCatch, StructuredStmt, structure_method};
use lazarus_classfile::{
    AccessFlags, BaseType, ClassFile, CodeAttribute, ConstantPool, ConstantValue, FieldInfo,
    FieldType, MemberRef, MethodInfo, ReturnType, parse_field_descriptor, parse_method_descriptor,
};
use lazarus_hierarchy::{is_blocking_jdk_call, is_fire_and_forget_method};
use lazarus_ir::deobf::{
    FieldEncoding, decode_field_multipliers_after, decode_field_multipliers_with_encodings,
};
use lazarus_ir::{
    ArrayElemType, BinOp, ClassHierarchy, CmpOp, DroppedParamsMap, InvokeKind, IrBlock,
    IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, IrType, LocalNames, LocalVar, MethodKey,
    NonNullSigs, StackReg, StaticFieldKey, TypeBucket, UnOp, accept_any_host, clamp_scissor_bounds,
    decode_jagstring_literals, decode_zkm_strings, deobfuscate_method, find_constant_int_fields,
    find_non_null_signatures_with_ctor_fields, find_param_int_ranges, find_readonly_params,
    find_unused_dummy_params, find_zkm_flow_flags, fold_constant_int_arrays,
    fold_post_deobf_opaque_predicates, hoist_field_initializers, hoist_late_static_initializers,
    inline_bitwise_op_wrappers, is_known_non_null_jdk_method, lift_method_named,
    simplify_int_obfuscations, strip_dead_class_literal_caches, strip_dead_write_only_fields,
    strip_monitors,
};
use lazarus_mapping::{
    MappingSet, NameResolver, ResolvedClass, ResolvedMethod, sanitize_member_ident,
};
use thiserror::Error;

use crate::generics::comparable::{
    self, COMPARABLE, COMPARATOR, comparison_type, signature_value_type,
};
use crate::jdk_map::{ImportCollector, is_jdk_interface, jdk_export_name, jdk_module_subpath};

#[derive(Debug, Error)]
pub enum EmitError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("IR error: {0}")]
    Ir(#[from] lazarus_ir::IrError),

    #[error("classfile error: {0}")]
    ClassFile(#[from] lazarus_classfile::ClassFileError),
}

pub type Result<T> = std::result::Result<T, EmitError>;

const CLIENT_PACKAGE_IMPORT: &str = "#client";

#[derive(Debug, Clone)]
pub struct EmitOptions {
    /// Non-class entries on the resource classpath, if the client opens resources.
    pub resources: BTreeMap<String, Vec<u8>>,
    /// Optional game label for README/HTML titles and notices (e.g. `osrs`, `rs2`, `rs2/beta`, `rs3`).
    /// When omitted, inferred from `mapping_path` when possible.
    pub game_label: Option<String>,
    /// Label printed in provenance comments (e.g. `225`, `647`).
    pub revision_label: Option<String>,
    /// Where the mapping lives in the rs-lazarus repository (e.g. `clients/rs2/742/mapping.tsv`),
    /// as the generated files' notice names it. Without it the notice assumes `clients/<rev>/`.
    pub mapping_path: Option<String>,
    /// Path or package specifier for `@lazarus/rt` (default: `@lazarus/rt`).
    pub runtime_package: String,
    /// Relative path from output project to `std/` for `package.json` dependency.
    pub runtime_local_path: Option<String>,
    /// Relocate Jagex-scattered static fields/methods back to their affinity owners and cluster
    /// unresolved shared globals into `StaticGroup_*` classes (`None` = auto-detect scattering).
    pub unscatter_statics: Option<bool>,
    /// Optional explicit path to the `zig` compiler used to build `std/csrc/` WASM kernels.
    pub zig_path: Option<String>,
    /// Optional `.sf2` SoundFont path to Opus-encode and bake directly into `tinymidipcm.wasm`
    /// (only used when the client actually pulls in `tinymidipcm`).
    pub soundfont_path: Option<String>,
    /// Optional explicit path to `ffmpeg` used to Opus-encode `--soundfont`.
    pub ffmpeg_path: Option<String>,
    /// Original jav_config.ws to ship verbatim in place of a generated configuration.
    pub jav_config: Option<Vec<u8>>,
    /// Optional launcher splash image (`(filename, bytes)`) shipped beside `jav_config.ws`; when
    /// present, `param=image=...` in `jav_config.ws` is rewritten to `filename`.
    pub splash_image: Option<(String, Vec<u8>)>,
    /// When the client was built (`YYYY-MM-DD`), which the generated files' notice states.
    pub client_built: Option<String>,
    /// Optional URL where the client's associated cache can be downloaded, linked in the README.
    pub cache_url: Option<String>,
    /// Print Java's primitive types (`int`, `short`, `byte`, `char`, `float`, `double`, `long`,
    /// aliases from `std/jvm/types.ts`) instead of `number` and `bigint`, for the WasmGC compiler.
    pub java_types: bool,
    /// Build `dist/` as the WasmGC client (`std/tools/wasm/build.ts`) instead of bundling the
    /// TypeScript as it is. Needs `java_types`.
    pub wasm: bool,
}

/// Set from [`EmitOptions::java_types`] for the type printers, which take no options.
static JAVA_TYPES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn java_types() -> bool {
    JAVA_TYPES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The TypeScript name of a primitive: Java's alias with [`EmitOptions::java_types`], else the JS
/// type.
fn primitive_ts(java: &'static str, imports: &mut ImportCollector) -> String {
    if java_types() {
        imports.use_jvm_type(java);
        return java.to_string();
    }
    if java == "long" { "bigint" } else { "number" }.to_string()
}

impl Default for EmitOptions {
    fn default() -> Self {
        Self {
            game_label: None,
            revision_label: None,
            mapping_path: None,
            resources: BTreeMap::new(),
            runtime_package: "@lazarus/rt".to_string(),
            runtime_local_path: None,
            unscatter_statics: None,
            zig_path: None,
            soundfont_path: None,
            ffmpeg_path: None,
            jav_config: None,
            splash_image: None,
            client_built: None,
            cache_url: None,
            java_types: false,
            wasm: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct EmitSummary {
    pub classes_emitted: usize,
    pub methods_emitted: usize,
    pub structured_methods: usize,
    pub dispatch_methods: usize,
    pub async_methods: usize,
    pub statics_methods_relocated: usize,
    pub statics_fields_relocated: usize,
    pub static_groups_created: usize,
}

/// Decompile an entire set of JVM classes into a strict TypeScript project directory.
pub fn analyze_project_statics(
    classes: &[ClassFile],
    mappings: &MappingSet,
) -> Result<(unscatter::StaticAffinityReport, NameResolver)> {
    let resolver = NameResolver::build(classes, mappings);
    let hierarchy = ClassHierarchy::from_classes(classes);
    let internal_classes: BTreeSet<String> = classes.iter().map(|c| c.this_class.clone()).collect();

    let mut lifted_by_class: Vec<Vec<IrMethod>> = Vec::with_capacity(classes.len());
    for cf in classes {
        let mut class_irs = Vec::with_capacity(cf.methods.len());
        for m in &cf.methods {
            let ir = lift_method_named(cf, m, &internal_classes, &hierarchy, None)?;
            class_irs.push(ir);
        }
        lifted_by_class.push(class_irs);
    }

    let _ = inline_bitwise_op_wrappers(classes, &mut lifted_by_class);
    for class_irs in &mut lifted_by_class {
        for ir in class_irs {
            simplify_int_obfuscations(ir);
        }
    }
    let _ = fold_constant_int_arrays(classes, &mut lifted_by_class, &hierarchy);
    let all_lifted: Vec<IrMethod> = lifted_by_class
        .iter()
        .flat_map(|v| v.iter().cloned())
        .collect();
    let flow_flags = find_zkm_flow_flags(classes, &all_lifted);
    let const_int_fields = find_constant_int_fields(classes, &all_lifted, &hierarchy);
    let param_ranges = find_param_int_ranges(classes, &all_lifted, &hierarchy, &const_int_fields);
    drop(all_lifted);
    for class_irs in &mut lifted_by_class {
        for ir in class_irs {
            deobfuscate_method(
                ir,
                &flow_flags,
                &param_ranges,
                &const_int_fields,
                &hierarchy,
            );
        }
    }
    fold_post_deobf_opaque_predicates(classes, &mut lifted_by_class, &hierarchy);
    decode_field_multipliers_with_encodings(classes, &mut lifted_by_class, &hierarchy);
    js5_index_store::connect(&mut lifted_by_class);
    let _dead_fields = strip_dead_write_only_fields(classes, &mut lifted_by_class, &hierarchy);
    decode_jagstring_literals(classes, &mut lifted_by_class);

    let report = unscatter::analyze_static_affinity(
        classes,
        &lifted_by_class,
        &resolver,
        &hierarchy,
        &internal_classes,
    );
    Ok((report, resolver))
}

pub fn emit_project(
    classes: &[ClassFile],
    mappings: &MappingSet,
    out_dir: &Path,
    options: &EmitOptions,
) -> Result<EmitSummary> {
    JAVA_TYPES.store(options.java_types, std::sync::atomic::Ordering::Relaxed);
    let input_classes = classes;
    let mut classes_owned: Vec<ClassFile> = classes.to_vec();
    let decoys = deadcode::drop_decoy_classes(&mut classes_owned);
    if decoys > 0 {
        eprintln!("dead code: left out {decoys} decoy copies of classes nothing refers to");
    }
    let dead_methods = deadcode::drop_uncalled_methods(&mut classes_owned, mappings);
    if dead_methods > 0 {
        eprintln!("dead code: left out {dead_methods} obfuscated methods nothing calls");
    }
    let inherited_declarations = declare_inherited_abstract_methods(&mut classes_owned);
    let classes = classes_owned.as_slice();
    let runtime_interfaces = collect_runtime_interfaces(classes);
    let mut resolver = NameResolver::build(&classes_owned, mappings);
    for (key, interface) in inherited_declarations {
        if let Some(method) = resolver.methods.get_mut(&key) {
            method.provenance = format!("inherited: {interface}.{}{}", key.1, key.2);
        }
    }
    let mut hierarchy = ClassHierarchy::from_classes(&classes_owned);
    let mut internal_classes: BTreeSet<String> =
        classes_owned.iter().map(|c| c.this_class.clone()).collect();
    let mut wasm_kernels = detect_wasm_kernels(&classes_owned);

    // Lift all methods across the JAR so whole-program ZKM flow-obfuscation analysis can
    // prove constant-zero flow flags before per-method deobfuscation & CFG structuring.
    let mut lifted_by_class: Vec<Vec<IrMethod>> = Vec::with_capacity(classes.len());
    for cf in classes {
        let mut class_irs = Vec::with_capacity(cf.methods.len());
        for m in &cf.methods {
            // Mapped names are applied while lifting: a `v` entry names one live range,
            // and javac reuses slots, so they cannot be recovered per slot afterwards.
            let rm = resolver.methods.get(&(
                cf.this_class.clone(),
                m.name.clone(),
                m.descriptor.clone(),
            ));
            let web_names: BTreeMap<(u16, u32), String> = rm
                .map(|rm| {
                    rm.local_webs
                        .iter()
                        .map(|(slot, start, name)| ((*slot, *start), name.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let names = rm.map(|rm| LocalNames {
                params: &rm.param_names,
                webs: &web_names,
            });
            let ir = lift_method_named(cf, m, &internal_classes, &hierarchy, names)?;
            class_irs.push(ir);
        }
        lifted_by_class.push(class_irs);
    }

    // Inline pure static bitwise wrapper methods (`a & b`, `a | b`, `a ^ b`) and normalize
    // obfuscated shifts / `^ -1` comparisons / signed add-sub BEFORE whole-program range analysis.
    let mut inlined_wrappers = inline_bitwise_op_wrappers(classes, &mut lifted_by_class);
    for class_irs in &mut lifted_by_class {
        for ir in class_irs {
            simplify_int_obfuscations(ir);
        }
    }
    let folded_const_arrs = fold_constant_int_arrays(classes, &mut lifted_by_class, &hierarchy);
    if folded_const_arrs > 0 {
        eprintln!("constant int[] tables: folded {folded_const_arrs} element loads");
    }

    let all_lifted: Vec<IrMethod> = lifted_by_class
        .iter()
        .flat_map(|v| v.iter().cloned())
        .collect();
    let flow_flags = find_zkm_flow_flags(classes, &all_lifted);
    let const_int_fields = find_constant_int_fields(classes, &all_lifted, &hierarchy);
    let param_ranges = find_param_int_ranges(classes, &all_lifted, &hierarchy, &const_int_fields);
    drop(all_lifted);
    for class_irs in &mut lifted_by_class {
        for ir in class_irs {
            deobfuscate_method(
                ir,
                &flow_flags,
                &param_ranges,
                &const_int_fields,
                &hierarchy,
            );
        }
    }
    fold_post_deobf_opaque_predicates(classes, &mut lifted_by_class, &hierarchy);
    let merge_encodings =
        |dst: &mut HashMap<(String, String, String), FieldEncoding>,
         src: HashMap<(String, String, String), FieldEncoding>| {
            for (k, v) in src {
                dst.entry(k)
                    .and_modify(|prev| *prev = prev.compose(v))
                    .or_insert(v);
            }
        };
    // Reflection and the JNI tables re-encode these, so outside code still sees the original bits.
    let mut field_encodings = HashMap::new();
    for _ in 0..3 {
        let extra =
            decode_field_multipliers_with_encodings(classes, &mut lifted_by_class, &hierarchy);
        if extra.is_empty() {
            break;
        }
        merge_encodings(&mut field_encodings, extra);
    }
    if !field_encodings.is_empty() {
        eprintln!(
            "integer fields: recovered {} encoder/decoder pairs",
            field_encodings.len()
        );
    }
    for class_irs in &mut lifted_by_class {
        for ir in class_irs {
            simplify_int_obfuscations(ir);
        }
    }
    if js5_index_store::connect(&mut lifted_by_class) {
        eprintln!("JS5: connected the unused main_file_cache.idx255 to the archive providers");
    }
    let zkm_strings = decode_zkm_strings(classes, &mut lifted_by_class, &hierarchy);
    if zkm_strings.calls_decrypted > 0 {
        eprintln!(
            "ZKM strings: decrypted {} calls, inlined {} table + {} single loads, dropped {} dead helpers",
            zkm_strings.calls_decrypted,
            zkm_strings.table_loads_inlined,
            zkm_strings.single_loads_inlined,
            zkm_strings.dead_helpers.len(),
        );
        inlined_wrappers.extend(zkm_strings.dead_helpers);
    }
    // Later cleanups can expose plain factors on copies between fields.
    let mut total_post_fields = 0usize;
    let mut last_field_codecs: HashMap<(String, String, String), FieldEncoding> = HashMap::new();
    for _ in 0..4 {
        let extra_fields = decode_field_multipliers_after(
            &classes_owned,
            &mut lifted_by_class,
            &hierarchy,
            &last_field_codecs,
        );
        last_field_codecs.extend(extra_fields.iter().map(|(k, v)| (k.clone(), *v)));
        let n_fields = extra_fields.len();
        merge_encodings(&mut field_encodings, extra_fields);
        if n_fields == 0 {
            break;
        }
        total_post_fields += n_fields;
        for class_irs in &mut lifted_by_class {
            for ir in class_irs {
                simplify_int_obfuscations(ir);
            }
        }
    }
    if total_post_fields > 0 {
        eprintln!(
            "integer fields: decoded {total_post_fields} more encoder/decoder pairs after cleanup"
        );
    }
    let classes = classes_owned.as_slice();
    let mut dead_fields = strip_dead_write_only_fields(classes, &mut lifted_by_class, &hierarchy);
    for _ in 0..3 {
        let extra_wrappers = inline_bitwise_op_wrappers(classes, &mut lifted_by_class);
        if extra_wrappers.is_empty() {
            break;
        }
        inlined_wrappers.extend(extra_wrappers);
        for class_irs in &mut lifted_by_class {
            for ir in class_irs {
                simplify_int_obfuscations(ir);
            }
        }
        fold_post_deobf_opaque_predicates(classes, &mut lifted_by_class, &hierarchy);
        dead_fields.extend(strip_dead_write_only_fields(
            classes,
            &mut lifted_by_class,
            &hierarchy,
        ));
    }
    decode_jagstring_literals(classes, &mut lifted_by_class);
    let clipped_edges = clamp_scissor_bounds(classes, &mut lifted_by_class, &hierarchy);
    if clipped_edges > 0 {
        eprintln!("scissor bounds: corrected {clipped_edges} upper edges");
    }
    let host_checks = accept_any_host(&mut lifted_by_class, &hierarchy);
    if host_checks > 0 {
        eprintln!("host allow-lists: {host_checks} accept any host");
    }
    resolve_constant_class_instantiation(classes, &mut lifted_by_class);
    let numeric_applet_params = applet::collect_numeric_params(&lifted_by_class, &hierarchy);
    let effective_jav_config: Option<std::borrow::Cow<'_, [u8]>> =
        options.jav_config.as_deref().map(|raw| {
            let (sanitized, fixed) =
                applet::sanitize_empty_numeric_params(raw, &numeric_applet_params);
            if !fixed.is_empty() {
                eprintln!(
                    "applet: defaulted {} empty numeric jav_config.ws param(s) to 0: {}",
                    fixed.len(),
                    fixed.join(", "),
                );
            }
            let base: std::borrow::Cow<'_, [u8]> = if fixed.is_empty() {
                std::borrow::Cow::Borrowed(raw)
            } else {
                std::borrow::Cow::Owned(sanitized)
            };
            match &options.splash_image {
                Some((name, _)) => {
                    std::borrow::Cow::Owned(applet::rewrite_image_param(&base, name))
                }
                None => base,
            }
        });
    let applet_params = applet::from_ir(
        &lifted_by_class,
        &hierarchy,
        &mappings.applet,
        effective_jav_config.as_deref(),
    );
    // A native method's body cannot be read, and its JNI symbol takes every parameter, so no
    // override family containing one may lose parameters.
    let mut keep_all_params: BTreeSet<MethodKey> = wasm_kernels
        .iter()
        .filter(|(_, k)| matches!(k, WasmKernel::Bzip2Decompress))
        .map(|(mk, _)| mk.clone())
        .collect();
    for cf in classes {
        for m in cf.methods.iter().filter(|m| m.access_flags.is_native()) {
            keep_all_params.insert((cf.this_class.clone(), m.name.clone(), m.descriptor.clone()));
        }
    }
    let mut dropped_params = {
        // A getstatic passed to an unused parameter can initialize its declaring class,
        // including a superclass or a default interface with an observable initializer.
        let mut can_initialize = classes
            .iter()
            .filter(|cf| cf.methods.iter().any(|m| m.name == "<clinit>"))
            .map(|cf| cf.this_class.clone())
            .collect();
        initialization::inherit_first_use(classes, input_classes, &mut can_initialize);
        find_unused_dummy_params(
            classes,
            &lifted_by_class,
            &hierarchy,
            &keep_all_params,
            &can_initialize,
        )
    };
    // What a dropped parameter's argument reads (an obfuscator's dummy constant field, say) is
    // read by nothing that is emitted.
    if blank_dropped_args(
        &mut lifted_by_class,
        &dropped_params,
        &internal_classes,
        &hierarchy,
    ) {
        dead_fields.extend(strip_dead_write_only_fields(
            classes,
            &mut lifted_by_class,
            &hierarchy,
        ));
        decode_jagstring_literals(classes, &mut lifted_by_class);
    }
    let (mut async_methods, mut monitor_methods, mut maybe_async, _forced_sync) =
        compute_async_methods_from_ir(classes, &lifted_by_class, mappings, &resolver);

    // Strip monitors from synchronous methods (JS single-threaded execution already guarantees
    // atomicity without `await`), while keeping `MonitorEnter`/`MonitorExit` on async methods so
    // concurrent fibers cannot interleave across `await` (e.g. `synchronized (cache_dat)` over IDB).
    for (cf, class_irs) in classes.iter().zip(lifted_by_class.iter_mut()) {
        for ir in class_irs.iter_mut() {
            let mkey = (
                cf.this_class.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            if !async_methods.contains(&mkey) {
                strip_monitors(ir, &hierarchy);
            }
        }
    }
    dead_fields.extend(strip_dead_class_literal_caches(
        classes,
        &mut lifted_by_class,
        &hierarchy,
    ));

    let ctor_plans = compute_ctor_plans(
        classes,
        &lifted_by_class,
        &resolver,
        &internal_classes,
        &async_methods,
        &dropped_params,
    );
    let native_ctors: HashSet<(String, String)> = ctor_plans
        .iter()
        .flat_map(|(cls, plan)| match plan {
            ClassCtorPlan::SingleNative {
                ctor_desc, folded, ..
            } => std::iter::once(ctor_desc)
                .chain(folded)
                .map(|d| (cls.clone(), d.clone()))
                .collect(),
            ClassCtorPlan::OverloadedNative { native_ctors, .. } => native_ctors
                .iter()
                .map(|e| (cls.clone(), e.ctor_desc.clone()))
                .collect(),
            _ => Vec::new(),
        })
        .collect();
    let shutdown_exposed = shutdown::exposed_origins(
        classes,
        &resolver,
        mappings,
        &collect_reflect_described(classes, &lifted_by_class, &internal_classes),
    );

    let mut hoisted_field_inits =
        hoist_field_initializers(classes, &mut lifted_by_class, &native_ctors);
    strip_redundant_default_clinit_writes(classes, &mut lifted_by_class, &hoisted_field_inits);

    // 1. Apply any explicit member relocations specified in the mapping file (e.g.
    //    `pkg/TargetClass.memberName` or `target` column). Always runs on every revision and
    //    pins those members so auto-unscattering respects the user's explicit placement.
    let (mut statics_methods_relocated, mut statics_fields_relocated, mut static_groups_created) =
        (0usize, 0usize, 0usize);
    let mapped_reloc_report = unscatter::build_mapped_relocations(&classes_owned, &resolver);
    if !mapped_reloc_report.relocations.is_empty() {
        let (m_moved, f_moved, syn_created) = unscatter::apply_static_relocations(
            &mapped_reloc_report,
            &mut classes_owned,
            &mut lifted_by_class,
            &mut resolver,
            &mut hierarchy,
            &mut internal_classes,
            &mut hoisted_field_inits,
            &mut wasm_kernels,
            &mut dropped_params,
            &mut async_methods,
            &mut monitor_methods,
            &mut maybe_async.sync,
            &mut maybe_async.conditional_bodies,
            &dead_fields,
            &inlined_wrappers,
        );
        statics_methods_relocated += m_moved;
        statics_fields_relocated += f_moved;
        static_groups_created += syn_created;
        strip_redundant_default_clinit_writes(
            &classes_owned,
            &mut lifted_by_class,
            &hoisted_field_inits,
        );
    }

    // 2. Whole-program static unscrambling: reunite Jagex-scattered static methods & fields with
    //    their true owner classes and group unresolved shared globals into cohesive `StaticGroup_*`
    //    classes (auto-enabled when heavy static scattering is detected, skipped on clean revs).
    if options.unscatter_statics != Some(false) {
        let affinity_report = unscatter::analyze_static_affinity(
            &classes_owned,
            &lifted_by_class,
            &resolver,
            &hierarchy,
            &internal_classes,
        );
        let should_apply =
            options.unscatter_statics == Some(true) || affinity_report.looks_scattered();
        if should_apply {
            let (m_moved, f_moved, syn_created) = unscatter::apply_static_relocations(
                &affinity_report,
                &mut classes_owned,
                &mut lifted_by_class,
                &mut resolver,
                &mut hierarchy,
                &mut internal_classes,
                &mut hoisted_field_inits,
                &mut wasm_kernels,
                &mut dropped_params,
                &mut async_methods,
                &mut monitor_methods,
                &mut maybe_async.sync,
                &mut maybe_async.conditional_bodies,
                &dead_fields,
                &inlined_wrappers,
            );
            statics_methods_relocated += m_moved;
            statics_fields_relocated += f_moved;
            static_groups_created += syn_created;
            strip_redundant_default_clinit_writes(
                &classes_owned,
                &mut lifted_by_class,
                &hoisted_field_inits,
            );
        }
    }
    // Statics are back in their own classes now, so a store into one is no longer a store into
    // another class's static (which could run that class's initializer): more initializers can
    // go to their declarations.
    hoist_late_static_initializers(
        &classes_owned,
        &mut lifted_by_class,
        &mut hoisted_field_inits,
        &native_ctors,
    );
    strip_redundant_default_clinit_writes(
        &classes_owned,
        &mut lifted_by_class,
        &hoisted_field_inits,
    );

    let classes_with_clinit: BTreeSet<String> = classes_owned
        .iter()
        .filter(|c| c.methods.iter().any(|m| m.name == "<clinit>"))
        .map(|c| c.this_class.clone())
        .collect();

    // Drop classes whose `<clinit>` became completely empty after hoisting pure initializers,
    // and promote TDZ-safe non-empty `<clinit>` bodies to native ES2022 `static { ... }` blocks
    // (or inline static field initializers) using true definition-time call-graph reachability.
    let mut clinit_plan = promote_clinits_by_def_graph(
        &classes_owned,
        &lifted_by_class,
        &resolver,
        &hierarchy,
        &internal_classes,
        classes_with_clinit,
        &async_methods,
        &hoisted_field_inits,
    );

    // If Jagex's static-field scattering left cyclic `<clinit>`s on core classes (e.g. `Node`,
    // `SubNode`, `StringNode`, `JagString`, `HashTable`), unscramble those scattered static fields
    // back to their sole user class (when unique) or a clean leaf `Statics` class so every class
    // uses idiomatic inline static initializers / `static { ... }` with ZERO `$clinit()` cycles!
    let mut cyclic_classes = clinit_plan
        .lazy
        .union(&clinit_plan.after_class)
        .cloned()
        .collect::<BTreeSet<_>>();
    if options.unscatter_statics != Some(false)
        && !cyclic_classes.is_empty()
        && unscatter_cyclic_clinit_statics(
            &mut classes_owned,
            &mut lifted_by_class,
            &mut resolver,
            &mut hierarchy,
            &mut internal_classes,
            &mut cyclic_classes,
            &clinit_plan.callbacks,
            &clinit_plan.intern_factories,
            &async_methods,
            &mut hoisted_field_inits,
        )
    {
        hoist_late_static_initializers(
            &classes_owned,
            &mut lifted_by_class,
            &mut hoisted_field_inits,
            &native_ctors,
        );
        strip_redundant_default_clinit_writes(
            &classes_owned,
            &mut lifted_by_class,
            &hoisted_field_inits,
        );
        let all_clinit_candidates: BTreeSet<String> = classes_owned
            .iter()
            .filter(|c| c.methods.iter().any(|m| m.name == "<clinit>"))
            .map(|c| c.this_class.clone())
            .collect();
        clinit_plan = promote_clinits_by_def_graph(
            &classes_owned,
            &lifted_by_class,
            &resolver,
            &hierarchy,
            &internal_classes,
            all_clinit_candidates,
            &async_methods,
            &hoisted_field_inits,
        );
    }

    let ClinitPlan {
        lazy: mut classes_with_clinit,
        eager: mut native_static_blocks,
        mut after_class,
        eval_first: def_eval_first,
        ..
    } = clinit_plan;
    let deferred_native_inits = defer_native_clinits(
        &classes_owned,
        &lifted_by_class,
        &mut classes_with_clinit,
        &async_methods,
    );
    let interface_inits =
        initialization::inherit_first_use(&classes_owned, input_classes, &mut classes_with_clinit);
    native_static_blocks.retain(|c| !classes_with_clinit.contains(c));
    after_class.retain(|c| !classes_with_clinit.contains(c));

    hoist_promoted_static_field_inits(
        &mut classes_owned,
        &mut lifted_by_class,
        &internal_classes,
        &classes_with_clinit,
        &mut native_static_blocks,
        &after_class,
        &async_methods,
        &native_ctors,
        &mut hoisted_field_inits,
    );

    let entry_applet = find_entry_applet(&classes_owned, &resolver);
    let jni_classes = collect_jni_classes(&classes_owned, &resolver);
    let reflect_described =
        collect_reflect_described(&classes_owned, &lifted_by_class, &internal_classes);
    let reflect_method_names = collect_reflect_method_names(&classes_owned);
    let shutdown_arrays = if let Some((applet, _)) = &entry_applet {
        let inlined = shutdown::inline(
            &mut classes_owned,
            &mut lifted_by_class,
            &mut resolver,
            applet,
            shutdown::Constraints {
                lazy_init: &classes_with_clinit,
                async_methods: &async_methods,
                exposed_origins: &shutdown_exposed,
                registry: shutdown::Registrations {
                    jni_classes: &jni_classes,
                    reflection_classes: &reflect_described,
                    reflection_methods: &reflect_method_names,
                },
            },
        );
        eprintln!(
            "shutdown: {} static cleanup helpers inlined, {} field clears, {} helper declarations removed",
            inlined.helpers, inlined.writes, inlined.removed
        );
        inlined.shutdown_only_arrays
    } else {
        HashSet::new()
    };

    // classes whose one `<init>` is the TypeScript `constructor`
    let native_ctor: HashMap<String, String> = ctor_plans
        .iter()
        .filter_map(|(cls, plan)| match plan {
            ClassCtorPlan::SingleNative { ctor_desc, .. } => Some((cls.clone(), ctor_desc.clone())),
            _ => None,
        })
        .collect();
    let optional_ctor: HashSet<String> = ctor_plans
        .iter()
        .filter(|(_, plan)| matches!(plan, ClassCtorPlan::SingleNative { optional: true, .. }))
        .map(|(cls, _)| cls.clone())
        .collect();
    let mut field_facts = fields::find_field_facts(
        &classes_owned,
        &lifted_by_class,
        &native_ctor,
        &optional_ctor,
        &jni_classes,
        &reflect_described,
        &hoisted_field_inits,
    );
    fields::drop_overwritten_field_inits(&mut hoisted_field_inits, &field_facts);
    let all_deobf: Vec<IrMethod> = lifted_by_class
        .iter()
        .flat_map(|v| v.iter().cloned())
        .collect();
    let mut non_null_sigs = find_non_null_signatures_with_ctor_fields(
        &classes_owned,
        &all_deobf,
        &hierarchy,
        hoisted_field_inits,
        field_facts.ctor_assigned.iter().filter(|(owner, _, _)| {
            // Native code can still store null after the constructor has initialized a field.
            !jni_classes.contains(owner)
                && matches!(ctor_plans.get(owner), Some(ClassCtorPlan::SingleNative { folded, optional: false, .. }) if folded.is_empty())
        }),
    );
    // a constructor parameter a folded constructor leaves `null` can be `null`
    for (cls, plan) in &ctor_plans {
        if let ClassCtorPlan::SingleNative {
            ctor_desc,
            defaults,
            ..
        } = plan
            && let Some(set) = non_null_sigs.non_null_params.get_mut(&(
                cls.clone(),
                "<init>".to_string(),
                ctor_desc.clone(),
            ))
        {
            let mkey = (cls.clone(), "<init>".to_string(), ctor_desc.clone());
            let dropped = dropped_params.get(&mkey);
            let kept: Vec<usize> = (0..parse_method_descriptor(ctor_desc)
                .map(|d| d.params.len())
                .unwrap_or(0))
                .filter(|i| !dropped.is_some_and(|d| d.contains(i)))
                .collect();
            for (k, d) in defaults.iter().enumerate() {
                if matches!(d, Some(CtorDefault::Const(IrExpr::Null)))
                    && let Some(orig) = kept.get(k)
                {
                    set.remove(orig);
                }
            }
        }
    }
    drop(all_deobf);
    // The runtime's JDK method returns non-null, so an override of one of its overloads does too.
    for cf in &classes_owned {
        for m in cf.methods.iter().filter(|m| !m.access_flags.is_static()) {
            let key = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
            if jdk_overload_guard(&m.name, &m.descriptor).is_some()
                && resolver
                    .methods
                    .get(&key)
                    .is_some_and(|rm| rm.is_jdk_override)
            {
                non_null_sigs.non_null_returns.insert(key);
            }
        }
    }

    let src_dir = out_dir.join("src");
    std::fs::create_dir_all(&src_dir)?;

    let mut summary = EmitSummary {
        classes_emitted: 0,
        methods_emitted: 0,
        structured_methods: 0,
        dispatch_methods: 0,
        async_methods: async_methods.len(),
        statics_methods_relocated,
        statics_fields_relocated,
        static_groups_created,
    };

    let finalizer_stand_ins =
        collect_finalizer_stand_ins(&classes_owned, &lifted_by_class, &async_methods);

    let generics = generics::find_generics(
        &classes_owned,
        &lifted_by_class,
        &internal_classes,
        &(&jni_classes | &reflect_described),
        &non_null_sigs.hoisted_field_inits,
        &async_methods,
    );
    if std::env::var("LAZARUS_DEBUG_GENERICS").is_ok() {
        eprint!("{}", generics.describe());
    }
    field_facts.non_null_until_shutdown = shutdown_arrays
        .into_iter()
        .filter(|key| {
            field_facts.array_lengths.contains_key(key)
                && non_null_sigs
                    .hoisted_field_inits
                    .get(key)
                    .and_then(fields::allocation_length)
                    .is_some()
        })
        .collect();

    let mut uses_jogl = false;
    let archive_uses_jogl = classes_owned.iter().any(|cf| {
        cf.constant_pool.entries.iter().any(|e| match e {
            lazarus_classfile::ConstantPoolEntry::Class { name_index } => cf
                .constant_pool
                .utf8(*name_index)
                .is_ok_and(crate::jdk_map::is_jogl_class),
            _ => false,
        })
    });
    let mut described: Vec<ClassDescription> = Vec::new();
    let mut jni_registered: Vec<ClassDescription> = Vec::new();
    let mut emitted_classes: Vec<(&str, &ResolvedClass, ImportCollector, String)> =
        Vec::with_capacity(classes_owned.len());
    let mut method_counts = Vec::with_capacity(classes_owned.len());
    let protected_ctors: HashSet<&str> = classes_owned
        .iter()
        .filter(|cf| cf.access_flags.is_abstract() && cf.methods.iter().any(|m| m.name == "<init>"))
        .map(|cf| cf.this_class.as_str())
        .collect();
    for (cf, class_irs) in classes_owned.iter().zip(lifted_by_class.iter()) {
        let rc = &resolver.classes[&cf.this_class];
        let (imports, body, m_total, m_struct, m_disp) = emit_class(
            cf,
            class_irs,
            &resolver,
            &hierarchy,
            &internal_classes,
            &classes_with_clinit,
            &native_static_blocks,
            after_class.contains(&cf.this_class),
            interface_inits
                .get(&cf.this_class)
                .map_or(&[], Vec::as_slice),
            &deferred_native_inits,
            &async_methods,
            &maybe_async,
            &monitor_methods,
            &wasm_kernels,
            &non_null_sigs,
            &ctor_plans,
            &protected_ctors,
            &dead_fields,
            &inlined_wrappers,
            &dropped_params,
            &runtime_interfaces,
            &jni_classes,
            &reflect_described,
            &field_encodings,
            &reflect_method_names,
            &finalizer_stand_ins,
            &mut described,
            &mut jni_registered,
            options,
            &generics,
            &field_facts,
            archive_uses_jogl,
        )?;
        if imports
            .ext_values
            .iter()
            .chain(imports.ext_types.iter())
            .any(|cls| crate::jdk_map::is_jogl_class(cls))
        {
            uses_jogl = true;
        }
        emitted_classes.push((&cf.this_class, rc, imports, body));
        method_counts.push((&cf.this_class, m_total, m_struct, m_disp));
    }
    wasm_dump::write(
        &classes_owned,
        &lifted_by_class,
        &resolver,
        &hierarchy,
        &non_null_sigs.hoisted_field_inits,
    )?;

    // Compute boot-entry and reflective roots before dead-class cleanup so we never drop any
    // class that `boot.ts` or `Class.forName(...)` instantiates by name.
    let mut boot_roots: BTreeSet<String> = BTreeSet::new();
    let boot_plan = if let Some((applet_obf, init_method_name)) = entry_applet {
        let signlink_audio = detect_signlink_audio(&classes_owned, &resolver);
        let provide_signlink = detect_provide_signlink(
            &classes_owned,
            &applet_obf,
            &resolver,
            &internal_classes,
            &ctor_plans,
            &async_methods,
            &dropped_params,
        );
        let init_is_native = ctor_plans
            .get(&applet_obf)
            .is_some_and(|p| p.supports_native_ctor("()V"));
        let reflective_classes = collect_reflective_classes(
            &classes_owned,
            &lifted_by_class,
            &resolver,
            &internal_classes,
            &ctor_plans,
            &async_methods,
        );
        boot_roots.insert(applet_obf.clone());
        for r in &reflective_classes {
            boot_roots.insert(r.binary_name.replace('.', "/"));
        }
        if let Some(sa) = &signlink_audio {
            for (obf, rc) in &resolver.classes {
                if rc.ts_name == sa.ts_name {
                    boot_roots.insert(obf.clone());
                }
            }
        }
        if let Some(ps) = &provide_signlink {
            for (obf, rc) in &resolver.classes {
                if rc.ts_name == ps.shell_ts_name || rc.ts_name == ps.signlink_ts_name {
                    boot_roots.insert(obf.clone());
                }
            }
        }
        Some((
            applet_obf,
            init_method_name,
            signlink_audio,
            provide_signlink,
            init_is_native,
            reflective_classes,
        ))
    } else {
        None
    };

    // Native code can name a registered class at run time.
    boot_roots.extend(jni_registered.iter().map(|d| d.class.clone()));
    // Statics may have all moved away, leaving an unreferenced holder. A class literal can
    // still use its bare reflection description. A callable throwing constructor needs its class.
    let dead_classes = cleanup::dead_classes(&emitted_classes, &boot_roots, &reflect_described);
    emitted_classes.retain(|(obf, ..)| !dead_classes.contains(*obf));
    for d in &mut described {
        if !dead_classes.contains(&d.class) {
            d.bare_args = None;
        }
    }
    summary.classes_emitted = emitted_classes.len();
    for (class, total, structured, dispatch) in method_counts {
        if !dead_classes.contains(class) {
            summary.methods_emitted += total;
            summary.structured_methods += structured;
            summary.dispatch_methods += dispatch;
        }
    }

    // Compute Tarjan SCCs on the internal value-import graph: classes in an SCC of size 1
    // participate in no circular import cycle and can be imported directly by relative path
    // (e.g. `import { Pix2D } from './Pix2D'`), while cyclic SCCs route through `$internal`.
    let cyclic_classes = compute_cyclic_classes(&emitted_classes);

    // Translation has succeeded: delete what earlier runs generated and this one does not
    // (renamed, moved or emptied classes) before writing.
    let written: BTreeSet<String> = emitted_classes
        .iter()
        .map(|(_, rc, ..)| format!("{}.ts", rc.mapped_path))
        .collect();
    let stale = cleanup::remove_stale_files(&src_dir, &written)?;
    if !dead_classes.is_empty() || stale > 0 {
        eprintln!(
            "cleanup: left out {} empty classes, removed {stale} stale generated files",
            dead_classes.len()
        );
    }

    // Ordinary Iterable calls are synchronous unless a Java iterator factory in the
    // translated program can suspend (e.g. a lazy ASN.1 sequence that decodes on access).
    let async_iterator = async_methods
        .iter()
        .any(|(_, name, desc)| name == "iterator" && desc == "()Ljava/util/Iterator;");
    // Only a class that names Iterable as its own supertype declares the suspending cursor. A
    // subclass that inherits it can still loop over a synchronous Iterable in its own methods.
    let declares_iterable: HashSet<&str> = classes_owned
        .iter()
        .filter(|cf| cf.interfaces.iter().any(|i| i == "java/lang/Iterable"))
        .map(|cf| cf.this_class.as_str())
        .collect();
    for (owner, rc, imports, body) in &emitted_classes {
        let header_imports = format_imports(
            imports,
            &resolver,
            &rc.mapped_path,
            &cyclic_classes,
            async_iterator,
            generics.iterator_may_suspend(owner) || generics.factory_cursor_may_suspend(owner),
            generics.factory_cursor_may_suspend(owner) && declares_iterable.contains(owner),
        );
        let mut ts_code = String::with_capacity(header_imports.len() + body.len() + 2);
        ts_code.push_str(&header_imports);
        if !header_imports.is_empty() {
            ts_code.push('\n');
        }
        ts_code.push_str(body);

        let rel_file = format!("{}.ts", rc.mapped_path);
        let full_path = src_dir.join(&rel_file);
        if let Some(parent) = full_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&full_path, ts_code)?;
    }

    // Emit `$internal.ts` barrel in strict topological inheritance + definition-time `<clinit>` /
    // hoisted-init order using uniform `export { ... } from './...'` direct live re-exports.
    let topo_order = topological_class_order(
        &classes_owned,
        &resolver,
        &internal_classes,
        &non_null_sigs.hoisted_field_inits,
        &def_eval_first,
    );
    let _ = std::fs::remove_file(src_dir.join("$clinit.ts"));
    let mut internal_exports = String::new();
    if classpath::write(
        &src_dir,
        input_classes,
        options.runtime_local_path.as_deref(),
    )? {
        internal_exports.push_str("import './$classpath';\n\n");
    }
    for cf in &topo_order {
        if dead_classes.contains(&cf.this_class) {
            continue;
        }
        let rc = &resolver.classes[&cf.this_class];
        let export_kw = if cf.access_flags.is_interface()
            && !interface_has_statics(cf)
            && !runtime_interfaces.contains(&cf.this_class)
        {
            "export type"
        } else {
            "export"
        };
        let _ = writeln!(
            internal_exports,
            "{export_kw} {{ {} }} from './{}'; // {}",
            rc.ts_name, rc.mapped_path, rc.provenance
        );
    }
    let factories: &[ReflectiveClassRef] = match &boot_plan {
        Some((.., reflective_classes)) => reflective_classes,
        None => &[],
    };
    let mut tables: Vec<&str> = Vec::new();
    // Legacy generated projects wrote inline byte arrays to `src/$resources.ts`; resources now live
    // as raw files under `resource/` (packed into `dist/client.js` by `tools/bundle.ts` and loaded
    // locally when running from `src/`).
    let _ = std::fs::remove_file(src_dir.join("$resources.ts"));
    let out_resource_dir = out_dir.join("resource");
    let _ = std::fs::remove_dir_all(&out_resource_dir);
    let mut resource_names: Vec<String> = Vec::new();
    for (name, bytes) in &options.resources {
        let normalized = name.replace('\\', "/");
        let segments: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
        if segments.is_empty()
            || segments
                .iter()
                .any(|&s| s == "." || s == ".." || s.contains(':'))
        {
            continue;
        }
        let mut dst = out_resource_dir.clone();
        for seg in &segments {
            dst.push(seg);
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(dst, bytes)?;
        resource_names.push(segments.join("/"));
    }
    if write_reflection_table(&src_dir, &described, factories)? {
        tables.push("$reflection");
    }
    // Which native libraries this client binds to, and how (the mapping's `jni` rows).
    let jni_bindings = vendor::jni_bindings_for(
        options.runtime_local_path.as_deref(),
        &classes_owned,
        mappings,
    )?;
    if write_jni_table(&src_dir, &jni_registered, &jni_bindings)? {
        tables.push("$jni");
    }
    if boot_plan.is_none() {
        // No entry module: load the tables with the classes.
        for t in &tables {
            let _ = writeln!(internal_exports, "import './{t}';");
        }
    }
    std::fs::write(src_dir.join("$internal.ts"), internal_exports)?;
    std::fs::write(src_dir.join("index.ts"), "export * from './$internal';\n")?;
    let all_import_refs: Vec<&ImportCollector> =
        emitted_classes.iter().map(|(_, _, imp, _)| imp).collect();
    let uses_bzip2_wasm = all_import_refs
        .iter()
        .any(|imp| imp.wasm_values.contains("Bzip2Wasm"));
    let uses_whirlpool_wasm = all_import_refs
        .iter()
        .any(|imp| imp.wasm_values.contains("WhirlpoolWasm"));
    let uses_inflate_wasm = all_import_refs.iter().any(|imp| {
        imp.ext_values.iter().chain(imp.ext_types.iter()).any(|c| {
            matches!(
                c.as_str(),
                "java/util/zip/Inflater"
                    | "java/util/zip/GZIPInputStream"
                    | "javax/imageio/ImageIO"
            )
        })
    });
    // ImageIO.read and Toolkit.createImage decode PNG and JPEG with image-decode.wasm once loaded.
    let uses_image_wasm = all_import_refs.iter().any(|imp| {
        imp.ext_values
            .iter()
            .chain(imp.ext_types.iter())
            .any(|c| matches!(c.as_str(), "javax/imageio/ImageIO" | "java/awt/Toolkit"))
    });
    let mut jni_libraries: Vec<&vendor::JniLibrary> =
        jni_bindings.iter().map(|b| b.library).collect();
    for lib in
        vendor::jni_libraries_by_package(options.runtime_local_path.as_deref(), &classes_owned)
    {
        if !jni_libraries.iter().any(|l| l.name == lib.name) {
            jni_libraries.push(lib);
        }
    }
    let script_libraries =
        vendor::script_libraries_for(options.runtime_local_path.as_deref(), &classes_owned);

    let page_title = notice::client_title(
        options.game_label.as_deref(),
        options.revision_label.as_deref(),
        options.mapping_path.as_deref(),
    );
    if let Some((
        applet_obf,
        init_method_name,
        signlink_audio,
        provide_signlink,
        init_is_native,
        _,
    )) = boot_plan
    {
        let rc = &resolver.classes[&applet_obf];
        let loader_applet_provider =
            find_loader_applet_provider(&classes_owned, &resolver, &applet_obf);
        write_boot_files(
            out_dir,
            &src_dir,
            &rc.ts_name,
            delegated_applet(&classes_owned, &resolver, &applet_obf),
            detect_applet_tunes(&resolver, &applet_obf).as_ref(),
            &init_method_name,
            init_is_native,
            options.wasm,
            options.revision_label.as_deref(),
            &page_title,
            signlink_audio.as_ref(),
            provide_signlink.as_ref(),
            &tables,
            &resource_names,
            uses_jogl,
            uses_bzip2_wasm,
            uses_inflate_wasm,
            uses_whirlpool_wasm,
            uses_image_wasm,
            &jni_libraries,
            &script_libraries,
            loader_applet_provider
                .as_ref()
                .map(|(c, m)| (c.as_str(), m.as_str())),
        )?;
    }
    vendor::vendor_runtime_std(
        out_dir,
        &src_dir,
        &all_import_refs,
        &jni_libraries,
        options.java_types,
        options.runtime_local_path.as_deref(),
        options.zig_path.as_deref(),
        options.soundfont_path.as_deref(),
        options.ffmpeg_path.as_deref(),
    )?;
    // the bundler, so the client can build its dist/ by itself
    let dev_deps = vendor::vendor_tools(
        out_dir,
        options.runtime_local_path.as_deref(),
        options.java_types,
    )?;
    write_project_configs(out_dir, &dev_deps, options.wasm)?;
    // every file says it is generated, and where to change it
    let config_path = out_dir.join("jav_config.ws");
    match &effective_jav_config {
        Some(original) => std::fs::write(config_path, original)?,
        None => std::fs::write(config_path, applet::config(&applet_params))?,
    }
    if let Some((name, bytes)) = &options.splash_image {
        std::fs::write(out_dir.join(name), bytes)?;
    }
    let about = notice::About::new(
        options.game_label.as_deref(),
        options.revision_label.as_deref(),
        options.mapping_path.as_deref(),
        options.client_built.as_deref(),
        options.cache_url.as_deref(),
        options.splash_image.as_ref().map(|(n, _)| n.as_str()),
        applet_params,
    )
    .with_host_check_deleted(host_checks > 0)
    .with_wasm(options.wasm);
    about.stamp(out_dir)?;
    if src_dir.join("boot.ts").is_file() {
        if options.wasm {
            vendor::build_wasm_client(out_dir, options.runtime_local_path.as_deref())?;
        } else {
            vendor::bundle_client(out_dir, options.runtime_local_path.as_deref())?;
        }
    }

    Ok(summary)
}

/// A client method the emitter gives a WebAssembly fast path ahead of its own body, which still
/// runs whenever the kernel declines (not loaded, or arguments it does not handle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasmKernel {
    /// `static int decompress(byte[] dest, int destLen, byte[] src, int srcLen, int srcOff)`.
    Bzip2Decompress,
    /// `static byte[] digest(byte[] bytes, ...)`: which parameters are the offset and length.
    WhirlpoolDigest { offset: usize, length: usize },
}

pub type WasmKernels = BTreeMap<MethodKey, WasmKernel>;

fn detect_wasm_kernels(classes: &[ClassFile]) -> WasmKernels {
    let mut out: WasmKernels = detect_bzip2_decompress_methods(classes)
        .into_iter()
        .map(|mk| (mk, WasmKernel::Bzip2Decompress))
        .collect();
    out.extend(detect_whirlpool_digest_methods(classes));
    out
}

/// Detects the client's one-shot Whirlpool digest of a byte range (JS5 index and group hashes).
///
/// The hash state is the class holding at least four `long[]` and two `byte[]` instance fields
/// (hash, block, cipher state and key words; buffer and bit length). A digest method is static,
/// takes a `byte[]` and two `int`s (plus a dummy in obfuscated builds), returns a `byte[]`,
/// constructs that state and allocates the 64-byte result. Revisions disagree on the parameter
/// order (647 has `(bytes, len, off)`, 742 `(bytes, off, len)`), so the body says which is which:
/// the length is what the bit count `8 * len` multiplies, the offset is what the copy loop adds
/// to its index when reading `bytes`.
fn detect_whirlpool_digest_methods(classes: &[ClassFile]) -> WasmKernels {
    use lazarus_classfile::Instruction as I;
    let states: BTreeSet<&str> = classes
        .iter()
        .filter(|cf| {
            let inst = || cf.fields.iter().filter(|f| !f.access_flags.is_static());
            inst().filter(|f| f.descriptor == "[J").count() >= 4
                && inst().filter(|f| f.descriptor == "[B").count() >= 2
        })
        .map(|cf| cf.this_class.as_str())
        .collect();
    let mut out = WasmKernels::new();
    if states.is_empty() {
        return out;
    }
    for cf in classes {
        for m in &cf.methods {
            if !m.access_flags.is_static() || !m.descriptor.ends_with(")[B") {
                continue;
            }
            let Ok(desc) = parse_method_descriptor(&m.descriptor) else {
                continue;
            };
            let is_int = |t: &FieldType| matches!(t, FieldType::Base(BaseType::Int));
            let small = |t: &FieldType| {
                matches!(
                    t,
                    FieldType::Base(
                        BaseType::Int | BaseType::Byte | BaseType::Short | BaseType::Boolean
                    )
                )
            };
            let params = &desc.params;
            let byte_array = |t: &FieldType| matches!(t, FieldType::Array(inner) if matches!(**inner, FieldType::Base(BaseType::Byte)));
            if !(params.len() == 3 || params.len() == 4)
                || !byte_array(&params[0])
                || !params[1..].iter().all(small)
            {
                continue;
            }
            let Some(code) = &m.code else { continue };
            let ins: Vec<&I> = code.instructions.iter().map(|d| &d.op).collect();
            let constructs_state = ins.iter().any(|op| {
                matches!(op, I::New(idx) if cf.constant_pool.class_name(*idx).is_ok_and(|n| states.contains(n)))
            });
            let allocates_digest = ins.windows(2).any(|w| {
                matches!(
                    w,
                    [
                        I::Bipush(64),
                        I::NewArray(lazarus_classfile::NewArrayType::Byte)
                    ]
                )
            });
            if !constructs_state || !allocates_digest {
                continue;
            }
            // Every parameter after `bytes` is one slot wide, so slot n is parameter n.
            let is_param_int = |slot: u16| {
                (slot as usize) < params.len() && slot > 0 && is_int(&params[slot as usize])
            };
            let length = ins.windows(3).find_map(|w| match w {
                [I::Bipush(8), I::ILoad(s), I::IMul] | [I::ILoad(s), I::Bipush(8), I::IMul]
                    if is_param_int(*s) =>
                {
                    Some(*s)
                }
                _ => None,
            });
            let Some(length) = length else { continue };
            let offset = ins.windows(4).find_map(|w| match w {
                [I::ILoad(a), I::ILoad(b), I::IAdd, I::BALoad] => [*a, *b]
                    .into_iter()
                    .find(|s| *s != length && is_param_int(*s)),
                _ => None,
            });
            let Some(offset) = offset else { continue };
            out.insert(
                (cf.this_class.clone(), m.name.clone(), m.descriptor.clone()),
                WasmKernel::WhirlpoolDigest {
                    offset: offset as usize,
                    length: length as usize,
                },
            );
        }
    }
    out
}

/// Detects RuneScape's headerless BZip2 decompression entry methods
/// (`static int decompress(byte[] dest, int destLen, byte[] src, int srcLen, int srcOff)`)
/// so the emitter can insert a zero-copy `Bzip2Wasm.decompress(...)` fast path with
/// automatic fallback to the decompiled pure-TS loop.
fn detect_bzip2_decompress_methods(classes: &[ClassFile]) -> BTreeSet<(String, String, String)> {
    // 1. Identify BZip2State classes (have >= 2 `[B` fields, >= 2 `[[I` fields, and a `18002` int constant in `<init>`)
    let mut bzip_state_classes: BTreeSet<String> = BTreeSet::new();
    for cf in classes {
        let byte_arrs = cf.fields.iter().filter(|f| f.descriptor == "[B").count();
        let int_2d_arrs = cf.fields.iter().filter(|f| f.descriptor == "[[I").count();
        let has_18002 = cf
            .fields
            .iter()
            .any(|f| matches!(f.constant_value, Some(ConstantValue::Integer(18002))))
            || cf.methods.iter().any(|m| {
                m.code.as_ref().is_some_and(|code| {
                    code.instructions
                        .iter()
                        .any(|ins| matches!(ins.op, lazarus_classfile::Instruction::Sipush(18002)))
                })
            });
        if byte_arrs >= 2 && int_2d_arrs >= 2 && has_18002 {
            bzip_state_classes.insert(cf.this_class.clone());
        }
    }

    // 2. Identify static `([BI[BII)I` methods that use a BZip2State: one their class holds in a
    // static field (225 onwards), or one they create for each call (the 186 beta).
    let mut result = BTreeSet::new();
    for cf in classes {
        let holds_state = cf.fields.iter().any(|f| {
            f.access_flags.is_static()
                && f.descriptor
                    .strip_prefix('L')
                    .and_then(|s| s.strip_suffix(';'))
                    .is_some_and(|cls| bzip_state_classes.contains(cls))
        });
        for m in &cf.methods {
            let creates_state = || {
                m.code.as_ref().is_some_and(|code| {
                    code.instructions.iter().any(|ins| {
                        matches!(ins.op, lazarus_classfile::Instruction::New(idx)
                            if cf.constant_pool.class_name(idx)
                                .is_ok_and(|cls| bzip_state_classes.contains(cls)))
                    })
                })
            };
            if m.access_flags.is_static()
                && m.descriptor == "([BI[BII)I"
                && (holds_state || creates_state())
            {
                result.insert((cf.this_class.clone(), m.name.clone(), m.descriptor.clone()));
            }
        }
    }
    result
}

/// Early JOGL HD builds without an archived `loader_gl.jar` (`503, 504, 506, 508`) ship an
/// unsigned `SignLink.run()` that only handles opcodes 1, 2, 4, 8, 9 and throws `Exception` on
/// opcode 10 (`loadGlNatives`) / 11 (`unloadGlNatives`). Since the browser runtime initializes
/// the WebGPU JOGL backend via `initJoglWebGpu()`, accept opcodes 10 and 11 as no-ops so HD starts.
fn allow_unsigned_jogl_signlink_natives(stmts: &mut [StructuredStmt]) {
    fn extract_eq_const(cond: &IrCondition) -> Option<(&IrExpr, i32)> {
        match cond {
            IrCondition::IntCmp {
                op: CmpOp::Eq,
                lhs,
                rhs: IrExpr::IntConst(v),
            } => Some((lhs, *v)),
            IrCondition::IntCmp {
                op: CmpOp::Eq,
                lhs: IrExpr::IntConst(v),
                rhs,
            } => Some((rhs, *v)),
            _ => None,
        }
    }

    fn is_ne_const(cond: &IrCondition, target: &IrExpr, val: i32) -> bool {
        match cond {
            IrCondition::IntCmp {
                op: CmpOp::Ne,
                lhs,
                rhs: IrExpr::IntConst(v),
            } => *v == val && lhs == target,
            IrCondition::IntCmp {
                op: CmpOp::Ne,
                lhs: IrExpr::IntConst(v),
                rhs,
            } => *v == val && rhs == target,
            _ => false,
        }
    }

    fn try_patch_chain(stmt: &mut StructuredStmt) -> bool {
        let Some((target, first_val)) = (match stmt {
            StructuredStmt::If { cond, .. } => extract_eq_const(cond).map(|(e, v)| (e.clone(), v)),
            _ => None,
        }) else {
            return false;
        };
        let mut seen = HashSet::new();
        seen.insert(first_val);
        let mut cur = stmt;
        loop {
            let StructuredStmt::If { else_body, .. } = cur else {
                return false;
            };
            if else_body.len() == 1
                && let StructuredStmt::If { cond, .. } = &else_body[0]
                && let Some((e, v)) = extract_eq_const(cond)
                && *e == target
            {
                seen.insert(v);
                cur = &mut else_body[0];
                continue;
            }
            // Must be the unsigned SignLink chain `{1, 2, 4, 8}` with no opcode `10` handler.
            if !seen.contains(&1)
                || !seen.contains(&2)
                || !seen.contains(&4)
                || !seen.contains(&8)
                || seen.contains(&10)
            {
                return false;
            }
            // Final else block begins with `if (opcode != 9) { throw new Exception(); }` followed
            // by the opcode 9 (`getDeclaredField`) body.
            let is_guard_9 = matches!(
                else_body.first(),
                Some(StructuredStmt::If {
                    cond,
                    then_body,
                    else_body: inner_else,
                }) if is_ne_const(cond, &target, 9)
                    && inner_else.is_empty()
                    && matches!(then_body.as_slice(), [StructuredStmt::Throw(_)])
            );
            if !is_guard_9 || else_body.len() < 2 {
                return false;
            }
            let guard = else_body.remove(0);
            let StructuredStmt::If {
                then_body: throw_body,
                ..
            } = guard
            else {
                unreachable!()
            };
            let body_9 = std::mem::take(else_body);
            *else_body = vec![StructuredStmt::If {
                cond: IrCondition::IntCmp {
                    op: CmpOp::Eq,
                    lhs: target.clone(),
                    rhs: IrExpr::IntConst(9),
                },
                then_body: body_9,
                else_body: vec![StructuredStmt::If {
                    cond: IrCondition::And(
                        Box::new(IrCondition::IntCmp {
                            op: CmpOp::Ne,
                            lhs: target.clone(),
                            rhs: IrExpr::IntConst(10),
                        }),
                        Box::new(IrCondition::IntCmp {
                            op: CmpOp::Ne,
                            lhs: target,
                            rhs: IrExpr::IntConst(11),
                        }),
                    ),
                    then_body: throw_body,
                    else_body: Vec::new(),
                }],
            }];
            return true;
        }
    }

    for stmt in stmts {
        if try_patch_chain(stmt) {
            return;
        }
        match stmt {
            StructuredStmt::Loop { body }
            | StructuredStmt::While { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::Block(body) => allow_unsigned_jogl_signlink_natives(body),
            StructuredStmt::TryCatch { try_body, catches } => {
                allow_unsigned_jogl_signlink_natives(try_body);
                for c in catches {
                    allow_unsigned_jogl_signlink_natives(&mut c.body);
                }
            }
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                allow_unsigned_jogl_signlink_natives(then_body);
                allow_unsigned_jogl_signlink_natives(else_body);
            }
            StructuredStmt::Labeled { body, .. } => {
                allow_unsigned_jogl_signlink_natives(std::slice::from_mut(body.as_mut()));
            }
            _ => {}
        }
    }
}

struct ProvideSignlinkRef {
    shell_ts_name: String,
    provide_method_name: String,
    signlink_ts_name: String,
    ctor_expr: String,
    is_async: bool,
}

/// Detects Jagex's loader-injected `static void providesignlink(<Signlink>)` hook on any class in
/// the applet's superclass chain when the target Signlink class has the full disk-caching 4-arg
/// constructor `(Applet, int storeId, String gameName, int indexCount)` (i.e. overlaid from
/// `loader.jar` rather than the unsigned stub whose 4th param is unused/dropped).
fn detect_provide_signlink(
    classes: &[ClassFile],
    applet_obf: &str,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    ctor_plans: &HashMap<String, ClassCtorPlan>,
    async_methods: &BTreeSet<(String, String, String)>,
    dropped_params: &DroppedParamsMap,
) -> Option<ProvideSignlinkRef> {
    let class_by_name: HashMap<&str, &ClassFile> = classes
        .iter()
        .map(|cf| (cf.this_class.as_str(), cf))
        .collect();
    let mut chain = vec![applet_obf.to_string()];
    chain.extend(resolver.superclass_chain(applet_obf));

    for owner in chain {
        let Some(&cf) = class_by_name.get(owner.as_str()) else {
            continue;
        };
        for m in &cf.methods {
            if !m.access_flags.is_static() || m.name != "providesignlink" {
                continue;
            }
            let Some(inner) = m
                .descriptor
                .strip_prefix("(L")
                .and_then(|s| s.strip_suffix(";)V"))
            else {
                continue;
            };
            if !internal_classes.contains(inner) {
                continue;
            }
            let Some(&sl_cf) = class_by_name.get(inner) else {
                continue;
            };
            // Match either the 4-arg Signlink constructor `(Applet, storeId, gameName, indexCount)`
            // (514-610) or the earlier 5-arg `(signed, Applet, storeId, gameName, indexCount)` (503-513).
            let ctor_candidates: &[(&str, usize, &[&str])] = &[
                (
                    "(Ljava/applet/Applet;ILjava/lang/String;I)V",
                    3,
                    &["applet", "32", "'runescape'", "64"],
                ),
                (
                    "(ZLjava/applet/Applet;ILjava/lang/String;I)V",
                    4,
                    &["true", "applet", "32", "'runescape'", "64"],
                ),
            ];
            let Some(&(ctor_desc, index_param, raw_args)) =
                ctor_candidates.iter().find(|&&(desc, _, _)| {
                    sl_cf
                        .methods
                        .iter()
                        .any(|cm| cm.name == "<init>" && cm.descriptor == desc)
                })
            else {
                continue;
            };
            // Only wire `providesignlink` when the Signlink constructor actually uses its indexCount
            // parameter, distinguishing real disk-caching Signlink from unsigned stubs.
            let mkey = (
                inner.to_string(),
                "<init>".to_string(),
                ctor_desc.to_string(),
            );
            if dropped_params
                .get(&mkey)
                .is_some_and(|d| d.contains(&index_param))
            {
                continue;
            }
            let shell_ts = resolver.classes[&owner].ts_name.clone();
            let provide_ts = resolver
                .resolve_method(&owner, &m.name, &m.descriptor)?
                .ts_name
                .clone();
            let sl_ts = resolver.classes[inner].ts_name.clone();
            let is_async = async_methods.contains(&mkey);
            let plan = ctor_plans.get(inner);
            let args_vec: Vec<&str> = raw_args
                .iter()
                .enumerate()
                .filter(|(i, _)| !dropped_params.get(&mkey).is_some_and(|d| d.contains(i)))
                .map(|(_, s)| *s)
                .collect();
            let args_str = args_vec.join(", ");
            let ctor_expr = if !is_async && plan.is_some_and(|p| p.supports_native_ctor(ctor_desc))
            {
                format!("new {sl_ts}({args_str})")
            } else {
                let rm = resolver.resolve_method(inner, "<init>", ctor_desc)?;
                let fac = ctor_factory_name(&rm.ts_name);
                if is_async {
                    format!("await {sl_ts}.{fac}({args_str})")
                } else {
                    format!("{sl_ts}.{fac}({args_str})")
                }
            };
            return Some(ProvideSignlinkRef {
                shell_ts_name: shell_ts,
                provide_method_name: provide_ts,
                signlink_ts_name: sl_ts,
                ctor_expr,
                is_async,
            });
        }
    }
    None
}

struct SignlinkBridgeRef {
    ts_name: String,
    startpriv_method: Option<String>,
    midi_field: Option<String>,
    midivol_field: Option<String>,
    midifade_field: Option<String>,
    wave_field: Option<String>,
    wavevol_field: Option<String>,
}

/// Detects old-rev `sign/signlink` lifecycle (`startpriv`) and audio bridge fields
/// (`midi`, `midivol`, `midifade`, `wave`, `wavevol`) used by RuneScape 186–289 clients.
fn detect_signlink_audio(
    classes: &[ClassFile],
    resolver: &NameResolver,
) -> Option<SignlinkBridgeRef> {
    // 225 onwards keep it in `sign/`; the 186 beta at the jar's root.
    let cf = classes
        .iter()
        .find(|c| c.this_class == "sign/signlink" || c.this_class == "signlink")?;
    let rc = resolver.classes.get(&cf.this_class)?;
    let resolve_f = |name: &str, desc: &str| -> Option<String> {
        resolver
            .fields
            .get(&(cf.this_class.clone(), name.to_string(), desc.to_string()))
            .map(|rf| rf.ts_name.clone())
    };
    let startpriv_method = resolver
        .methods
        .get(&(
            cf.this_class.clone(),
            "startpriv".to_string(),
            "(Ljava/net/InetAddress;)V".to_string(),
        ))
        .map(|rm| rm.ts_name.clone());
    let midi_field = resolve_f("midi", "Ljava/lang/String;");
    let midivol_field = resolve_f("midivol", "I");
    let midifade_field = resolve_f("midifade", "I");
    let wave_field = resolve_f("wave", "Ljava/lang/String;");
    let wavevol_field = resolve_f("wavevol", "I");
    if startpriv_method.is_none() && midi_field.is_none() {
        return None;
    }
    Some(SignlinkBridgeRef {
        ts_name: rc.ts_name.clone(),
        startpriv_method,
        midi_field,
        midivol_field,
        midifade_field,
        wave_field,
        wavevol_field,
    })
}

/// The calls the RuneScape 2 beta (186) applet answers for its page, which played its music:
/// `gettune()`, `getjingle()` and `getjinglelen()` (their TypeScript names).
struct AppletTunes {
    tune: String,
    jingle: String,
    jingle_length: String,
}

fn detect_applet_tunes(resolver: &NameResolver, owner: &str) -> Option<AppletTunes> {
    let method =
        |name: &str, desc: &str| Some(resolver.resolve_method(owner, name, desc)?.ts_name.clone());
    Some(AppletTunes {
        tune: method("gettune", "()Ljava/lang/String;")?,
        jingle: method("getjingle", "()Ljava/lang/String;")?,
        jingle_length: method("getjinglelen", "()I")?,
    })
}

/// A loader can supply its own Applet to a separate game instance (the GameStub interface).
fn delegated_applet(
    classes: &[ClassFile],
    resolver: &NameResolver,
    owner: &str,
) -> Option<[String; 5]> {
    if resolver
        .superclass_chain(owner)
        .iter()
        .any(|s| s == "java/applet/Applet")
    {
        return None;
    }
    let method = |name: &str, desc: &str| {
        let resolved = resolver.resolve_method(owner, name, desc)?;
        let cf = classes
            .iter()
            .find(|cf| cf.this_class == resolved.obf_owner)?;
        cf.methods.iter().find(|m| {
            m.name == name
                && m.descriptor == desc
                && m.access_flags.is_public()
                && !m.access_flags.is_static()
        })?;
        Some(resolved.ts_name.clone())
    };
    Some([
        method("supplyApplet", "(Ljava/applet/Applet;)V")?,
        method("init", "()V")?,
        method("start", "()V")?,
        method("stop", "()V")?,
        method("destroy", "()V")?,
    ])
}

fn find_entry_applet(classes: &[ClassFile], resolver: &NameResolver) -> Option<(String, String)> {
    // Collect all concrete classes that transitively extend `java/applet/Applet`
    let mut candidates: Vec<&ClassFile> = classes
        .iter()
        .filter(|cf| {
            !cf.access_flags.is_interface()
                && !cf.access_flags.is_abstract()
                && resolver
                    .superclass_chain(&cf.this_class)
                    .iter()
                    .any(|s| s == "java/applet/Applet")
        })
        .collect();

    if candidates.is_empty() {
        candidates.extend(classes.iter().filter(|cf| {
            !cf.access_flags.is_interface()
                && !cf.access_flags.is_abstract()
                && cf
                    .methods
                    .iter()
                    .any(|m| m.name == "<init>" && m.descriptor == "()V")
                && delegated_applet(classes, resolver, &cf.this_class).is_some()
        }));
    }

    // Prefer class named `client` (standard RS2 entry), otherwise deepest subclass in chain
    candidates.sort_by(|a, b| {
        let a_client = a.this_class == "client" || a.this_class.ends_with("/client");
        let b_client = b.this_class == "client" || b.this_class.ends_with("/client");
        b_client
            .cmp(&a_client)
            .then_with(|| {
                resolver
                    .superclass_chain(&b.this_class)
                    .len()
                    .cmp(&resolver.superclass_chain(&a.this_class).len())
            })
            .then_with(|| a.this_class.cmp(&b.this_class))
    });

    let chosen = candidates.first()?;
    let init_name = resolver
        .resolve_method(&chosen.this_class, "<init>", "()V")
        .map(|rm| rm.ts_name.clone())
        .unwrap_or_else(|| format!("$init_{}_0", resolver.classes[&chosen.this_class].ts_name));
    Some((chosen.this_class.clone(), init_name))
}

/// `Class.forName("x").newInstance()` with a constant name is `new X()` when `x` is a client
/// class that call can construct: concrete, with a non-private no-argument constructor (it runs the
/// same static initializer and constructor). Later analyses then see an ordinary constructor call,
/// and the class needs no reflection metadata for it.
fn resolve_constant_class_instantiation(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
) {
    use lazarus_ir::temps::{stmt_exprs_mut, term_visit_mut, visit_exprs_mut};
    let by_name: HashMap<&str, &ClassFile> = classes
        .iter()
        .map(|cf| (cf.this_class.as_str(), cf))
        .collect();
    let constructible = |name: &str| {
        by_name.get(name).is_some_and(|cf| {
            !cf.access_flags.is_interface()
                && !cf.access_flags.is_abstract()
                && cf.methods.iter().any(|m| {
                    m.name == "<init>" && m.descriptor == "()V" && !m.access_flags.is_private()
                })
        })
    };
    let mut rewrite = |e: &mut IrExpr| {
        if let IrExpr::Invoke {
            method,
            receiver: Some(recv),
            args,
            ..
        } = e
            && method.owner == "java/lang/Class"
            && method.name == "newInstance"
            && args.is_empty()
            && let IrExpr::Invoke {
                method: for_name,
                args: name_args,
                ..
            } = recv.as_ref()
            && for_name.owner == "java/lang/Class"
            && for_name.name == "forName"
            && for_name.descriptor == "(Ljava/lang/String;)Ljava/lang/Class;"
            && let [IrExpr::StringConst(name)] = name_args.as_slice()
        {
            let internal = name.replace('.', "/");
            if constructible(&internal) {
                *e = IrExpr::NewObject {
                    class: internal,
                    ctor_desc: "()V".to_string(),
                    args: Vec::new(),
                };
            }
        }
    };
    for irs in lifted_by_class.iter_mut() {
        for ir in irs.iter_mut() {
            for b in &mut ir.blocks {
                for s in &mut b.stmts {
                    for e in stmt_exprs_mut(s) {
                        visit_exprs_mut(e, &mut rewrite);
                    }
                }
                term_visit_mut(&mut b.terminator, &mut rewrite);
            }
        }
    }
}

/// What `Class.describe` publishes about one class, for the generated `$reflection.ts`.
struct ClassDescription {
    class: String,
    ts_name: String,
    /// The arguments after the class: its JVM name and members.
    args: String,
    /// The JVM name and supertypes alone, for a reflection-described class that is left out because
    /// it holds nothing (typically a holder whose statics all moved away, still named by a class
    /// literal): reflection can find it by name without a generated class behind it.
    bare_args: Option<String>,
}

/// Writes `src/$reflection.ts`: everything reflection can ask about the client's classes in one
/// table (`Class.describe`: JVM name, supertypes, fields, constructors; `Class.register`: what
/// `Class.forName(name).newInstance()` constructs), instead of a static block in every class.
/// Returns whether there was anything to write.
fn write_reflection_table(
    src_dir: &Path,
    described: &[ClassDescription],
    factories: &[ReflectiveClassRef],
) -> Result<bool> {
    let path = src_dir.join("$reflection.ts");
    if described.is_empty() && factories.is_empty() {
        let _ = std::fs::remove_file(&path);
        return Ok(false);
    }
    // a class left out as empty (`bare_args`) is described without a constructor to import
    let mut symbols: BTreeSet<&str> = described
        .iter()
        .filter(|d| d.bare_args.is_none())
        .map(|d| d.ts_name.as_str())
        .collect();
    symbols.extend(factories.iter().map(|f| f.ts_name.as_str()));
    let mut out = String::new();
    out.push_str("// What reflection can ask about the client's classes, by JVM name: supertypes, fields and\n");
    out.push_str("// constructors (Class.describe), and what Class.forName(name).newInstance() builds (Class.register).\n");
    out.push_str("import { Class } from './std/java/lang/Class';\n");
    if !symbols.is_empty() {
        let _ = writeln!(
            out,
            "import {{ {} }} from '.';",
            symbols.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    out.push('\n');
    for d in described {
        match &d.bare_args {
            Some(bare) => {
                let _ = writeln!(out, "Class.describe(null, {bare});");
            }
            None => {
                let _ = writeln!(out, "Class.describe({}, {});", d.ts_name, d.args);
            }
        }
    }
    if !factories.is_empty() {
        out.push('\n');
        for f in factories {
            let _ = writeln!(
                out,
                "Class.register('{}', {});",
                f.binary_name.replace('\'', "\\'"),
                f.factory_expr
            );
        }
    }
    std::fs::write(path, out)?;
    Ok(true)
}

/// Writes `src/$jni.ts`: every class native code can reach, with its fields and methods by JVM
/// name and descriptor (`registerJniClass`), instead of a static block in every class, and how
/// this client binds to each native library named after itself (`bindJniLibrary`). Returns
/// whether there was anything to write.
fn write_jni_table(
    src_dir: &Path,
    registered: &[ClassDescription],
    bindings: &[vendor::JniBinding],
) -> Result<bool> {
    let path = src_dir.join("$jni.ts");
    if registered.is_empty() && bindings.is_empty() {
        let _ = std::fs::remove_file(&path);
        return Ok(false);
    }
    let mut out = String::new();
    out.push_str("// The client classes native code can reach, with their fields and methods by JVM name and\n");
    out.push_str("// descriptor, for the JNI bridge's lookups (FindClass, GetFieldID, GetMethodID, ...), and\n");
    out.push_str("// which export of a native library each of the client's natives is.\n");
    let mut jni_imports = Vec::new();
    if !bindings.is_empty() {
        jni_imports.push("bindJniLibrary");
    }
    if !registered.is_empty() {
        jni_imports.push("registerJniClass");
    }
    let _ = writeln!(
        out,
        "import {{ {} }} from './std/jvm/jni';",
        jni_imports.join(", ")
    );
    if !registered.is_empty() {
        let symbols: BTreeSet<&str> = registered.iter().map(|d| d.ts_name.as_str()).collect();
        let _ = writeln!(
            out,
            "import {{ {} }} from '.';",
            symbols.into_iter().collect::<Vec<_>>().join(", ")
        );
        out.push('\n');
        for d in registered {
            let _ = writeln!(out, "registerJniClass({}, {});", d.ts_name, d.args);
        }
    }
    for b in bindings {
        out.push('\n');
        let _ = writeln!(
            out,
            "// What {} calls this client's natives and the members it reaches (the mapping's `jni` rows).",
            b.library.name
        );
        let _ = writeln!(
            out,
            "bindJniLibrary({}, {{",
            quote_ts_string(b.library.name)
        );
        for (label, entries) in [("natives", &b.natives), ("members", &b.members)] {
            if entries.is_empty() {
                continue;
            }
            let _ = writeln!(out, "    {label}: {{");
            for (key, value) in entries {
                let _ = writeln!(
                    out,
                    "        {}: {},",
                    quote_ts_string(key),
                    quote_ts_string(value)
                );
            }
            out.push_str("    },\n");
        }
        out.push_str("});\n");
    }
    std::fs::write(path, out)?;
    Ok(true)
}

struct ReflectiveClassRef {
    binary_name: String,
    ts_name: String,
    factory_expr: String,
}

fn collect_for_name_literals_expr(e: &IrExpr, out: &mut BTreeSet<String>) {
    match e {
        IrExpr::ClassConst(class) => {
            out.insert(format!("{CLASS_LITERAL_TAG}{}", class.replace('/', ".")));
        }
        IrExpr::Invoke {
            method,
            receiver,
            args,
            ..
        } => {
            if method.owner == "java/lang/Class"
                && method.name == "forName"
                && let Some(IrExpr::StringConst(s)) = args.first()
            {
                out.insert(s.clone());
            } else if method.descriptor == "(Ljava/lang/String;)Ljava/lang/Class;"
                && let Some(IrExpr::StringConst(s)) = args.first()
            {
                // `X.class` before Java 5: a synthetic static `class$("X")` helper.
                out.insert(format!("{CLASS_LITERAL_TAG}{s}"));
            }
            if let Some(r) = receiver {
                collect_for_name_literals_expr(r, out);
            }
            for a in args {
                collect_for_name_literals_expr(a, out);
            }
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        } => collect_for_name_literals_expr(operand, out),
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            collect_for_name_literals_expr(lhs, out);
            collect_for_name_literals_expr(rhs, out);
        }
        IrExpr::NewObject { args, .. }
        | IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_for_name_literals_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_for_name_literals_cond(cond, out);
            collect_for_name_literals_expr(then_expr, out);
            collect_for_name_literals_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_for_name_literals_cond(c: &IrCondition, out: &mut BTreeSet<String>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_for_name_literals_expr(lhs, out);
            collect_for_name_literals_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_for_name_literals_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_for_name_literals_cond(a, out);
            collect_for_name_literals_cond(b, out);
        }
    }
}

fn collect_reflective_classes(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    ctor_plans: &HashMap<String, ClassCtorPlan>,
    async_methods: &BTreeSet<(String, String, String)>,
) -> Vec<ReflectiveClassRef> {
    let literals = gather_class_name_literals(lifted_by_class);
    let class_by_name: HashMap<&str, &ClassFile> = classes
        .iter()
        .map(|cf| (cf.this_class.as_str(), cf))
        .collect();
    let mut refs = Vec::new();
    // Class literals (`X.class`) are not instantiated by name; only Class.forName targets are.
    for lit in literals
        .into_iter()
        .filter(|l| !l.starts_with(CLASS_LITERAL_TAG))
    {
        let internal = lit.replace('.', "/");
        if !internal_classes.contains(&internal) {
            continue;
        }
        let Some(&cf) = class_by_name.get(internal.as_str()) else {
            continue;
        };
        if cf.access_flags.is_interface() || cf.access_flags.is_abstract() {
            continue;
        }
        let has_zero_ctor = cf
            .methods
            .iter()
            .any(|m| m.name == "<init>" && m.descriptor == "()V");
        if !has_zero_ctor {
            continue;
        }
        if async_methods.contains(&(internal.clone(), "<init>".to_string(), "()V".to_string())) {
            continue;
        }
        let rc = &resolver.classes[&internal];
        let plan = ctor_plans.get(&internal);
        let factory_expr = if plan.is_some_and(|p| p.supports_native_ctor("()V")) {
            format!("() => new {}()", rc.ts_name)
        } else if let Some(rm) = resolver.resolve_method(&internal, "<init>", "()V") {
            let fac = ctor_factory_name(&rm.ts_name);
            format!("() => {}.{}()", rc.ts_name, fac)
        } else {
            format!("() => new {}()", rc.ts_name)
        };
        refs.push(ReflectiveClassRef {
            binary_name: lit,
            ts_name: rc.ts_name.clone(),
            factory_expr,
        });
    }
    refs
}

/// Marks a name passed to a `class$` helper (a class literal) rather than to Class.forName.
const CLASS_LITERAL_TAG: &str = "\u{0}classlit:";

/// Class names the bytecode turns into Class objects: Class.forName arguments as they are, and
/// class literals prefixed with [`CLASS_LITERAL_TAG`].
fn gather_class_name_literals(lifted_by_class: &[Vec<IrMethod>]) -> BTreeSet<String> {
    let mut literals = BTreeSet::new();
    for class_irs in lifted_by_class {
        for ir in class_irs {
            for bb in &ir.blocks {
                for stmt in &bb.stmts {
                    match stmt {
                        IrStmt::AssignLocal { value, .. }
                        | IrStmt::AssignTemp { value, .. }
                        | IrStmt::AssignStackReg { value, .. }
                        | IrStmt::PutStatic { value, .. }
                        | IrStmt::Expr(value)
                        | IrStmt::MonitorEnter(value)
                        | IrStmt::MonitorExit(value) => {
                            collect_for_name_literals_expr(value, &mut literals);
                        }
                        IrStmt::PutField {
                            receiver, value, ..
                        } => {
                            collect_for_name_literals_expr(receiver, &mut literals);
                            collect_for_name_literals_expr(value, &mut literals);
                        }
                        IrStmt::ArrayStore {
                            array,
                            index,
                            value,
                            ..
                        } => {
                            collect_for_name_literals_expr(array, &mut literals);
                            collect_for_name_literals_expr(index, &mut literals);
                            collect_for_name_literals_expr(value, &mut literals);
                        }
                    }
                }
                match &bb.terminator {
                    IrTerminator::CondBranch { cond, .. } => {
                        collect_for_name_literals_cond(cond, &mut literals);
                    }
                    IrTerminator::Switch { expr, .. } | IrTerminator::Throw(expr) => {
                        collect_for_name_literals_expr(expr, &mut literals);
                    }
                    IrTerminator::Return(Some(expr)) => {
                        collect_for_name_literals_expr(expr, &mut literals);
                    }
                    _ => {}
                }
            }
        }
    }
    literals
}

/// Drops redundant writes of default zero/false/null values to `cf.this_class` static fields
/// in `<clinit>` block 0 before any earlier write or potential read/call that could observe them.
fn strip_redundant_default_clinit_writes(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    hoisted_field_inits: &HashMap<StaticFieldKey, IrExpr>,
) {
    for (cf, class_irs) in classes.iter().zip(lifted_by_class.iter_mut()) {
        let Some(clinit) = class_irs.iter_mut().find(|m| m.method_name == "<clinit>") else {
            continue;
        };
        if clinit.blocks.len() != 1
            || !matches!(clinit.blocks[0].terminator, IrTerminator::Return(None))
        {
            continue;
        }
        let b0 = &mut clinit.blocks[0];
        let mut written_or_read: HashSet<StaticFieldKey> = hoisted_field_inits
            .keys()
            .filter(|(owner, _, _)| owner == &cf.this_class)
            .cloned()
            .collect();
        let mut remove_indices: HashSet<usize> = HashSet::new();

        for (idx, st) in b0.stmts.iter().enumerate() {
            match st {
                IrStmt::PutStatic { field, value } if field.owner == cf.this_class => {
                    let key = (
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    let is_default_zero = match (field.descriptor.as_str(), value) {
                        ("Z" | "B" | "S" | "C" | "I", IrExpr::IntConst(0)) => true,
                        ("J", IrExpr::LongConst(0)) => true,
                        ("F", IrExpr::FloatConst(v)) if *v == 0.0 && !v.is_sign_negative() => true,
                        ("D", IrExpr::DoubleConst(v)) if *v == 0.0 && !v.is_sign_negative() => true,
                        (d, IrExpr::Null) if d.starts_with('L') || d.starts_with('[') => true,
                        _ => false,
                    };
                    if is_default_zero && !written_or_read.contains(&key) {
                        remove_indices.insert(idx);
                    } else {
                        collect_self_static_reads_expr(value, &cf.this_class, &mut written_or_read);
                        written_or_read.insert(key);
                    }
                }
                _ => {
                    // After any non-`PutStatic` statement (e.g. a loop or method call), stop
                    // assuming fields are still at their default zero values.
                    break;
                }
            }
        }
        if !remove_indices.is_empty() {
            let mut i = 0usize;
            b0.stmts.retain(|_| {
                let keep = !remove_indices.contains(&i);
                i += 1;
                keep
            });
        }
    }
}

fn collect_self_static_reads_expr(e: &IrExpr, self_cls: &str, out: &mut HashSet<StaticFieldKey>) {
    match e {
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. }
            if field.owner == self_cls =>
        {
            out.insert((
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ));
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_self_static_reads_expr(lhs, self_cls, out);
            collect_self_static_reads_expr(rhs, self_cls, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => collect_self_static_reads_expr(operand, self_cls, out),
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_self_static_reads_expr(array, self_cls, out);
            collect_self_static_reads_expr(index, self_cls, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_self_static_reads_expr(r, self_cls, out);
            }
            for a in args {
                collect_self_static_reads_expr(a, self_cls, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_self_static_reads_expr(a, self_cls, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_self_static_reads_cond(cond, self_cls, out);
            collect_self_static_reads_expr(then_expr, self_cls, out);
            collect_self_static_reads_expr(else_expr, self_cls, out);
        }
        _ => {}
    }
}

fn collect_self_static_reads_cond(
    c: &IrCondition,
    self_cls: &str,
    out: &mut HashSet<StaticFieldKey>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_self_static_reads_expr(lhs, self_cls, out);
            collect_self_static_reads_expr(rhs, self_cls, out);
        }
        IrCondition::IsNull { expr, .. } => collect_self_static_reads_expr(expr, self_cls, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_self_static_reads_cond(a, self_cls, out);
            collect_self_static_reads_cond(b, self_cls, out);
        }
    }
}

/// Takes the static initializers still lazy only because they call native methods out of the lazy
/// set: they become `static { deferNativeInit(owners, () => { ... }) }`, run by the JNI runtime
/// just before the first call into those owners' natives, instead of a `$clinit()` call at every
/// use of the class. Returns the deferred classes with the owners of the natives they call.
fn defer_native_clinits(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    classes_with_clinit: &mut BTreeSet<String>,
    async_methods: &BTreeSet<(String, String, String)>,
) -> BTreeMap<String, BTreeSet<String>> {
    let native_methods: HashSet<(String, String, String)> = classes
        .iter()
        .flat_map(|cf| {
            cf.methods
                .iter()
                .filter(|m| m.access_flags.is_native())
                .map(|m| (cf.this_class.clone(), m.name.clone(), m.descriptor.clone()))
        })
        .collect();
    let mut deferred = BTreeMap::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        if !classes_with_clinit.contains(&cf.this_class)
            || async_methods.contains(&(
                cf.this_class.clone(),
                "<clinit>".to_string(),
                "()V".to_string(),
            ))
        {
            continue;
        }
        let Some(cl) = irs.iter().find(|m| m.method_name == "<clinit>") else {
            continue;
        };
        let mut direct_calls = Vec::new();
        collect_method_direct_calls(cl, &mut direct_calls);
        let owners: BTreeSet<String> = direct_calls
            .iter()
            .filter(|(_, o, n, d)| native_methods.contains(&(o.clone(), n.clone(), d.clone())))
            .map(|(_, o, _, _)| o.clone())
            .collect();
        if owners.is_empty() {
            continue;
        }
        classes_with_clinit.remove(&cf.this_class);
        deferred.insert(cf.this_class.clone(), owners);
    }
    deferred
}

struct ClinitPlan {
    lazy: BTreeSet<String>,
    eager: BTreeSet<String>,
    /// Eager initializers whose callees need the exported class binding to be live.
    after_class: BTreeSet<String>,
    eval_first: BTreeSet<(String, String)>,
    /// Keep the original field assignments and callback together until first use.
    callbacks: BTreeSet<String>,
    /// Pure literal factories backed only by an encapsulated intern cache.
    intern_factories: HashSet<MethodKey>,
}

/// Promote initializers whose dependencies can all be bound before the class definition.
#[allow(clippy::too_many_arguments)]
fn promote_clinits_by_def_graph(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    _resolver: &NameResolver,
    hierarchy: &ClassHierarchy,
    internal_classes: &BTreeSet<String>,
    mut classes_with_clinit: BTreeSet<String>,
    async_methods: &BTreeSet<MethodKey>,
    hoisted_field_inits: &HashMap<StaticFieldKey, IrExpr>,
) -> ClinitPlan {
    // Index all lifted IR methods and subtype relationships for sound call-graph traversal.
    let mut method_index: HashMap<MethodKey, &IrMethod> = HashMap::new();
    let mut clinit_by_class: HashMap<&str, &IrMethod> = HashMap::new();
    let mut methods_by_sig: HashMap<(&str, &str), Vec<&IrMethod>> = HashMap::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            method_index.insert(
                (
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                ),
                ir,
            );
            if ir.method_name == "<clinit>" {
                clinit_by_class.insert(cf.this_class.as_str(), ir);
            } else if !ir.is_static && ir.method_name != "<init>" {
                methods_by_sig
                    .entry((ir.method_name.as_str(), ir.descriptor.as_str()))
                    .or_default()
                    .push(ir);
            }
        }
    }

    // Build subtype closure (superclasses + interfaces) for virtual/interface dispatch resolution.
    let iface_map: HashMap<&str, &[String]> = classes
        .iter()
        .map(|c| (c.this_class.as_str(), c.interfaces.as_slice()))
        .collect();
    let mut ancestors_of: HashMap<&str, HashSet<String>> = HashMap::new();
    for cf in classes {
        let mut ancs = HashSet::new();
        let mut stack = vec![cf.this_class.clone()];
        while let Some(cur) = stack.pop() {
            if !ancs.insert(cur.clone()) {
                continue;
            }
            if let Some(sup) = hierarchy.superclass(&cur) {
                stack.push(sup.to_string());
            }
            if let Some(ifaces) = iface_map.get(cur.as_str()) {
                for iface in *ifaces {
                    stack.push(iface.clone());
                }
            }
        }
        ancestors_of.insert(cf.this_class.as_str(), ancs);
    }

    // Direct hoisted static field value dependencies per class.
    let mut hoisted_deps_by_class: HashMap<String, HashSet<String>> = HashMap::new();
    let mut hoisted_calls_by_class = HashMap::new();
    for ((owner, _, _), expr) in hoisted_field_inits {
        let entry = hoisted_deps_by_class.entry(owner.clone()).or_default();
        collect_expr_value_deps(expr, internal_classes, entry);
        entry.remove(owner);
        collect_expr_direct_calls(
            expr,
            hoisted_calls_by_class.entry(owner.clone()).or_default(),
        );
    }
    // Hoisted constructor/method calls (e.g. `static X = new Self(...)`) run during module
    // evaluation of `owner`, so any internal class their bodies construct or reference must be
    // defined before `owner`.
    for (owner, initial_calls) in &hoisted_calls_by_class {
        let mut deps = hoisted_deps_by_class.remove(owner).unwrap_or_default();
        let mut visited_methods: HashSet<MethodKey> = HashSet::new();
        let mut worklist: std::collections::VecDeque<MethodKey> = initial_calls
            .iter()
            .map(|(_, o, n, d)| (o.clone(), n.clone(), d.clone()))
            .collect();
        while let Some(mk) = worklist.pop_front() {
            if !visited_methods.insert(mk.clone()) {
                continue;
            }
            if internal_classes.contains(&mk.0) && &mk.0 != owner {
                deps.insert(mk.0.clone());
            }
            if mk.1 == "<init>"
                && &mk.0 != owner
                && let Some(nested) = hoisted_calls_by_class.get(&mk.0)
            {
                for (_, o, n, d) in nested {
                    let nmk = (o.clone(), n.clone(), d.clone());
                    if !visited_methods.contains(&nmk) {
                        worklist.push_back(nmk);
                    }
                }
            }
            if let Some(&ir) = method_index.get(&mk) {
                let mut mdeps = HashSet::new();
                collect_method_value_deps(ir, internal_classes, &mut mdeps);
                for d in mdeps {
                    if &d != owner {
                        deps.insert(d);
                    }
                }
                let mut next_calls = Vec::new();
                collect_method_direct_calls(ir, &mut next_calls);
                for (_, o, n, d) in next_calls {
                    if internal_classes.contains(&o) {
                        if &o != owner {
                            deps.insert(o.clone());
                        }
                        let nmk = (o, n, d);
                        if !visited_methods.contains(&nmk) {
                            worklist.push_back(nmk);
                        }
                    }
                }
            }
        }
        let mut supers: Vec<String> = Vec::new();
        for d in &deps {
            let mut cur = hierarchy.superclass(d);
            while let Some(sup) = cur {
                if internal_classes.contains(sup) && sup != owner {
                    supers.push(sup.to_string());
                }
                cur = hierarchy.superclass(sup);
            }
        }
        deps.extend(supers);
        if !deps.is_empty() {
            hoisted_deps_by_class.insert(owner.clone(), deps);
        }
    }

    // Seed the guaranteed-acyclic definition-time DAG with inheritance + already-hoisted edges.
    let mut def_dag: HashMap<String, HashSet<String>> = HashMap::new();
    for cf in classes {
        if let Some(sup) = &cf.super_class
            && internal_classes.contains(sup)
            && sup != &cf.this_class
        {
            def_dag
                .entry(cf.this_class.clone())
                .or_default()
                .insert(sup.clone());
        }
        if let Some(hdeps) = hoisted_deps_by_class.get(&cf.this_class) {
            for d in hdeps {
                if d != &cf.this_class && !val_graph_can_reach(&def_dag, d, &cf.this_class) {
                    def_dag
                        .entry(cf.this_class.clone())
                        .or_default()
                        .insert(d.clone());
                }
            }
        }
    }

    // 1. First drop every class whose `<clinit>` is already empty (and has no lazy superclass).
    loop {
        let prev = classes_with_clinit.clone();
        for cf in classes {
            if !classes_with_clinit.contains(&cf.this_class) {
                continue;
            }
            let is_empty = match clinit_by_class.get(cf.this_class.as_str()) {
                None => true,
                Some(cl) => {
                    cl.blocks.len() == 1
                        && cl.blocks[0].stmts.is_empty()
                        && matches!(cl.blocks[0].terminator, IrTerminator::Return(None))
                }
            };
            if is_empty {
                classes_with_clinit.remove(&cf.this_class);
            }
        }
        if classes_with_clinit == prev {
            break;
        }
    }

    // Java native libraries may not yet have been loaded during module evaluation.
    let native_methods: HashSet<MethodKey> = classes
        .iter()
        .flat_map(|cf| {
            cf.methods
                .iter()
                .filter(|m| m.access_flags.is_native())
                .map(|m| (cf.this_class.clone(), m.name.clone(), m.descriptor.clone()))
        })
        .collect();

    // Find classes touched transitively by each initializer. If it reaches a callback in
    // external code, its dependencies cannot be established from this JAR.
    let intern_caches = initialization::find_intern_caches(
        classes,
        lifted_by_class,
        hierarchy,
        internal_classes,
        async_methods,
        hoisted_field_inits,
    );
    let mutable_accesses = initialization::mutable_static_accesses(
        lifted_by_class,
        hierarchy,
        &intern_caches.cache_fields,
    );
    let mut reach_info = HashMap::new();
    let mut callbacks = BTreeSet::new();
    for cf in classes {
        if !classes_with_clinit.contains(&cf.this_class) {
            continue;
        }
        let info = compute_clinit_def_deps(
            &cf.this_class,
            classes,
            &method_index,
            &clinit_by_class,
            &methods_by_sig,
            &ancestors_of,
            &hoisted_deps_by_class,
            &mutable_accesses,
            hierarchy,
            internal_classes,
            None,
        );
        if let Some(info) = info {
            reach_info.insert(cf.this_class.clone(), info);
        } else {
            callbacks.insert(cf.this_class.clone());
        }
    }

    // Prefer the initializers with the fewest dependencies when choosing definition order.
    let mut native_static_blocks: BTreeSet<String> = BTreeSet::new();
    let mut after_class = BTreeSet::new();
    let mut read_at_startup = HashSet::new();
    let mut ordered_candidates: Vec<String> = classes_with_clinit.iter().cloned().collect();
    ordered_candidates.sort_by_key(|cls| {
        (
            reach_info
                .get(cls)
                .map(|info| info.dependencies.len())
                .unwrap_or(usize::MAX),
            cls.clone(),
        )
    });

    // Give ordinary static blocks first choice of definition order.
    for after_definition in [false, true] {
        for cls in &ordered_candidates {
            if !classes_with_clinit.contains(cls) {
                continue;
            }
            let Some(info) = reach_info.get(cls) else {
                continue;
            };
            if info.references_self != after_definition {
                continue;
            }
            let Some(cl) = clinit_by_class.get(cls.as_str()) else {
                classes_with_clinit.remove(cls);
                continue;
            };
            if async_methods.contains(&(cls.clone(), "<clinit>".to_string(), "()V".to_string())) {
                continue;
            }
            let mut direct_calls = Vec::new();
            collect_method_direct_calls(cl, &mut direct_calls);
            if direct_calls
                .iter()
                .any(|(_, o, n, d)| native_methods.contains(&(o.clone(), n.clone(), d.clone())))
            {
                continue;
            }
            let structured = structure_method(cl);
            if matches!(structured.as_slice(), [StructuredStmt::Dispatch { .. }]) {
                continue;
            }
            let emit_slice = if matches!(structured.last(), Some(StructuredStmt::Return(None))) {
                &structured[..structured.len() - 1]
            } else {
                &structured[..]
            };
            if stmts_contain_return(emit_slice) {
                continue;
            }

            let mut touched = info.dependencies.clone();
            if after_definition {
                // A local initializer can still throw, for example on integer division by
                // zero. Only advance one that an eager initializer already demands at boot.
                if !read_at_startup.contains(cls) {
                    continue;
                }
                // A called method can read the published class while its initializer runs.
                // Every dependency's definition and the root's field declarations must still
                // be able to finish before publication. Check those separately.
                let Some(definitions) = compute_clinit_def_deps(
                    cls,
                    classes,
                    &method_index,
                    &clinit_by_class,
                    &methods_by_sig,
                    &ancestors_of,
                    &hoisted_deps_by_class,
                    &mutable_accesses,
                    hierarchy,
                    internal_classes,
                    Some((&touched, &hoisted_calls_by_class)),
                ) else {
                    continue;
                };
                if definitions.references_self {
                    continue;
                }
                touched.extend(definitions.dependencies);
                if !clinit_effects_are_local(
                    cls,
                    &touched,
                    info.methods.union(&definitions.methods),
                    &method_index,
                    &native_methods,
                    hoisted_field_inits,
                ) {
                    continue;
                }
            }
            // Check that ordering every `dep in touched \ {cls}` before `cls` creates NO cycle in `def_dag`.
            let creates_cycle = touched
                .iter()
                .filter(|d| *d != cls)
                .any(|d| val_graph_can_reach(&def_dag, d, cls));
            if creates_cycle {
                continue;
            }

            for d in &touched {
                if d != cls {
                    def_dag.entry(cls.clone()).or_default().insert(d.clone());
                }
            }
            classes_with_clinit.remove(cls);
            native_static_blocks.insert(cls.clone());
            if after_definition {
                after_class.insert(cls.clone());
            } else if let Some(entry) = cl.blocks.first()
                && entry.exception_edges.is_empty()
                && let Some(IrStmt::PutStatic {
                    field: target,
                    value: IrExpr::GetStatic { field: source, .. },
                }) = entry.stmts.first()
                && target.owner == *cls
            {
                // The first instruction that can trigger another class reads this field
                // unconditionally, outside a Java exception handler.
                read_at_startup.insert(source.owner.clone());
            }
        }
    }

    let mut eval_first = BTreeSet::new();
    for (owner, deps) in def_dag {
        for dep in deps {
            if dep != owner {
                eval_first.insert((owner.clone(), dep));
            }
        }
    }

    ClinitPlan {
        lazy: classes_with_clinit,
        eager: native_static_blocks,
        after_class,
        eval_first,
        callbacks,
        intern_factories: intern_caches.factories,
    }
}

/// Unscrambles scattered static fields out of cyclic `<clinit>` classes (e.g. `Node`, `SubNode`,
/// `StringNode`, `JagString`, `HashTable`, `KeyboardHandler` in rev 400–742 clients where Jagex's
/// obfuscator randomly scattered static fields and `<clinit>` initializers onto unrelated classes).
///
/// For each scattered static field (or intra-`<clinit>` alias group like `a = pack(...); b = a;`)
/// that is never used by its current class's own instance methods or constructors:
/// - If exactly one non-cyclic concrete class reads/writes it, relocate the field and its `<clinit>`
///   initializer directly onto that owning class!
/// - Otherwise (shared across multiple classes, e.g. `LocalizedText` / global tables), relocate it
///   onto a synthetic leaf `Statics` class (preserving original `obf:` provenance comments).
///
/// Breaking these artificial `<clinit>` cycles lets every class use idiomatic inline static field
/// initializers or ES2022 `static { ... }` blocks with zero `$clinit()` boilerplate and zero TDZ.
#[allow(clippy::too_many_arguments)]
fn unscatter_cyclic_clinit_statics(
    classes: &mut Vec<ClassFile>,
    lifted_by_class: &mut Vec<Vec<IrMethod>>,
    resolver: &mut NameResolver,
    hierarchy: &mut ClassHierarchy,
    internal_classes: &mut BTreeSet<String>,
    classes_with_clinit: &mut BTreeSet<String>,
    callbacks: &BTreeSet<String>,
    intern_factories: &HashSet<MethodKey>,
    async_methods: &BTreeSet<MethodKey>,
    hoisted_field_inits: &mut HashMap<StaticFieldKey, IrExpr>,
) -> bool {
    let static_free_ctors = lazarus_ir::find_static_free_ctors(classes, lifted_by_class);
    let first_use = initialization::first_use_owners_with_intern(
        classes,
        lifted_by_class,
        hoisted_field_inits,
        intern_factories,
        &static_free_ctors,
    );

    // Index classes by obf name
    let class_idx: HashMap<String, usize> = classes
        .iter()
        .enumerate()
        .map(|(i, c)| (c.this_class.clone(), i))
        .collect();

    // If `unscatter` already populated `$Statics` with static helper methods (e.g. `arraycopy`),
    // putting cyclic `<clinit>` fields back onto `$Statics` would leave a cycle whenever those
    // `<clinit>` initializers transitively call a helper on `$Statics`. Use a fresh method-free
    // leaf class `$StaticInits` in that case.
    let (statics_obf, statics_ts_name) = if class_idx
        .get("$Statics")
        .is_some_and(|&i| classes[i].methods.iter().any(|m| m.name != "<clinit>"))
    {
        ("$StaticInits", "StaticInits")
    } else {
        ("$Statics", "Statics")
    };

    // Detect static shutdown null-out methods (whose body consists solely of `PutStatic(_, Null)`)
    // so they don't count as a "real user" preventing single-owner recovery.
    let mut nullout_methods: HashSet<MethodKey> = HashSet::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            if ir.is_static
                && ir.method_name != "<clinit>"
                && ir.blocks.len() == 1
                && matches!(ir.blocks[0].terminator, IrTerminator::Return(None))
                && !ir.blocks[0].stmts.is_empty()
                && ir.blocks[0].stmts.iter().all(|s| {
                    matches!(
                        s,
                        IrStmt::PutStatic {
                            value: IrExpr::Null,
                            ..
                        }
                    )
                })
            {
                nullout_methods.insert((
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                ));
            }
        }
    }

    // Collect, for every static field key `(owner, name, desc)`:
    // - whether `owner`'s own instance methods or `<init>` touch it
    // - which classes access it in real (non-`<clinit>`, non-nullout) methods
    let mut touched_by_own_instance: HashSet<StaticFieldKey> = HashSet::new();
    let mut real_user_classes: HashMap<StaticFieldKey, BTreeSet<String>> = HashMap::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            let mkey = (
                cf.this_class.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            let is_clinit = ir.method_name == "<clinit>";
            let is_nullout = nullout_methods.contains(&mkey);
            let is_own_instance = !ir.is_static;
            let mut refs: HashSet<StaticFieldKey> = HashSet::new();
            collect_all_static_field_refs_method(ir, &mut refs);
            for fk in refs {
                if is_own_instance && fk.0 == cf.this_class {
                    touched_by_own_instance.insert(fk.clone());
                }
                if !is_clinit && !is_nullout {
                    real_user_classes
                        .entry(fk)
                        .or_default()
                        .insert(cf.this_class.clone());
                }
            }
        }
    }

    // Candidate relocation plan per cyclic class
    struct RelocGroup {
        src_cls: String,
        target_cls: String,
        stmts: Vec<IrStmt>,
        fields: Vec<StaticFieldKey>,
    }

    let mut groups: Vec<RelocGroup> = Vec::new();
    let mut cleared_clinit_classes: HashSet<String> = HashSet::new();
    let mut existing_ts_names_by_cls: HashMap<String, HashSet<String>> = HashMap::new();
    for cf in classes.iter() {
        let mut names = HashSet::new();
        for f in &cf.fields {
            if let Some(rf) =
                resolver
                    .fields
                    .get(&(cf.this_class.clone(), f.name.clone(), f.descriptor.clone()))
            {
                names.insert(rf.ts_name.clone());
            }
        }
        existing_ts_names_by_cls.insert(cf.this_class.clone(), names);
    }

    let cyclic_list: Vec<String> = classes_with_clinit.iter().cloned().collect();
    for cls in &cyclic_list {
        // The ordinary relocation pass also pins packaged classes. Their class initializers
        // can bind native libraries on first use. Moving one into the shared Statics class
        // would defer unrelated Java fields until the first JNI call. A callback can observe
        // fields assigned earlier in the same initializer, so keep those statements together.
        if cls.contains('/') || callbacks.contains(cls) || first_use.contains(cls) {
            continue;
        }
        let Some(&ci) = class_idx.get(cls) else {
            continue;
        };
        if classes[ci].access_flags.is_interface() {
            continue;
        }
        if async_methods.contains(&(cls.clone(), "<clinit>".to_string(), "()V".to_string())) {
            continue;
        }
        let Some(clinit) = lifted_by_class[ci]
            .iter()
            .find(|m| m.method_name == "<clinit>")
        else {
            continue;
        };
        if clinit.blocks.len() != 1
            || !matches!(clinit.blocks[0].terminator, IrTerminator::Return(None))
        {
            continue;
        }

        // Only unscramble straight-line `<clinit>`s (unique `PutStatic` to `cls`, plus optional
        // standalone `IrStmt::Expr` side-effect calls).
        let b0 = &clinit.blocks[0];
        let mut seen_fields: HashSet<StaticFieldKey> = HashSet::new();
        let mut stmt_entries: Vec<(Option<StaticFieldKey>, usize)> = Vec::new();
        let mut can_unscatter = !b0.stmts.is_empty();

        for (si, st) in b0.stmts.iter().enumerate() {
            match st {
                IrStmt::PutStatic { field, .. } if field.owner == *cls => {
                    let fk = (
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    if touched_by_own_instance.contains(&fk) || !seen_fields.insert(fk.clone()) {
                        can_unscatter = false;
                        break;
                    }
                    // Only move fields declared on this class. A singleton constant must
                    // initialize here even when every reader belongs to a different class.
                    if !classes[ci].fields.iter().any(|f| {
                        f.access_flags.is_static()
                            && f.name == field.name
                            && f.descriptor == field.descriptor
                            && !unscatter::is_own_type_constant(cls, f)
                    }) {
                        can_unscatter = false;
                        break;
                    }
                    stmt_entries.push((Some(fk), si));
                }
                IrStmt::Expr(_) => {
                    stmt_entries.push((None, si));
                }
                _ => {
                    can_unscatter = false;
                    break;
                }
            }
        }
        if !can_unscatter {
            continue;
        }

        // Build union-find over `stmt_entries` so intra-`<clinit>` aliases (`f2 = f1`) stay together.
        let n = stmt_entries.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn uf_find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        let mut fk_to_entry: HashMap<StaticFieldKey, usize> = HashMap::new();
        for (ei, (fk_opt, _)) in stmt_entries.iter().enumerate() {
            if let Some(fk) = fk_opt {
                fk_to_entry.insert(fk.clone(), ei);
            }
        }
        for (ei, (_, si)) in stmt_entries.iter().enumerate() {
            let mut self_reads: HashSet<StaticFieldKey> = HashSet::new();
            if let IrStmt::PutStatic { value, .. } = &b0.stmts[*si] {
                collect_self_static_reads_expr(value, cls, &mut self_reads);
            }
            for rk in self_reads {
                if let Some(&other_ei) = fk_to_entry.get(&rk) {
                    let ra = uf_find(&mut parent, ei);
                    let rb = uf_find(&mut parent, other_ei);
                    if ra != rb {
                        parent[rb] = ra;
                    }
                } else {
                    // Reads a non-`<clinit>` field of `cls` -- keep safe by checking if hoisted;
                    // if not relocated, `cls` reference still works since `cls` is defined first!
                }
            }
        }

        let mut comp_members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for ei in 0..n {
            let r = uf_find(&mut parent, ei);
            comp_members.entry(r).or_default().push(ei);
        }

        for (_, members) in comp_members {
            let mut g_stmts = Vec::new();
            let mut g_fields = Vec::new();
            let mut g_users: BTreeSet<String> = BTreeSet::new();
            let mut g_val_deps: HashSet<String> = HashSet::new();
            let mut has_expr_only = false;

            for ei in members {
                let (ref fk_opt, si) = stmt_entries[ei];
                let st = b0.stmts[si].clone();
                if let IrStmt::PutStatic { value, .. } = &st {
                    collect_expr_value_deps(value, internal_classes, &mut g_val_deps);
                } else {
                    has_expr_only = true;
                }
                g_stmts.push(st);
                if let Some(fk) = fk_opt {
                    if let Some(us) = real_user_classes.get(fk) {
                        g_users.extend(us.iter().cloned());
                    }
                    g_fields.push(fk.clone());
                }
            }

            // Pick target class: sole non-cyclic concrete user class if cleanly compatible,
            // otherwise the synthetic leaf `Statics` / `StaticInits` class.
            let mut target_cls = statics_obf.to_string();
            if !has_expr_only && g_users.len() == 1 {
                let sole = g_users.iter().next().unwrap();
                if sole != cls
                    && !sole.contains('/')
                    && !first_use.contains(sole)
                    && !classes_with_clinit.contains(sole)
                    && !g_val_deps.contains(sole)
                    && let Some(&ui) = class_idx.get(sole)
                    && !classes[ui].access_flags.is_interface()
                    && !async_methods.contains(&(
                        sole.clone(),
                        "<clinit>".to_string(),
                        "()V".to_string(),
                    ))
                {
                    let clinit_ok = match lifted_by_class[ui]
                        .iter()
                        .find(|m| m.method_name == "<clinit>")
                    {
                        None => true,
                        Some(m) => {
                            m.blocks.len() == 1
                                && matches!(m.blocks[0].terminator, IrTerminator::Return(None))
                        }
                    };
                    let no_name_collision =
                        existing_ts_names_by_cls.get(sole).is_some_and(|existing| {
                            g_fields.iter().all(|fk| {
                                resolver
                                    .fields
                                    .get(fk)
                                    .is_some_and(|rf| !existing.contains(&rf.ts_name))
                            })
                        });
                    if clinit_ok && no_name_collision {
                        if let Some(existing) = existing_ts_names_by_cls.get_mut(sole) {
                            for fk in &g_fields {
                                if let Some(rf) = resolver.fields.get(fk) {
                                    existing.insert(rf.ts_name.clone());
                                }
                            }
                        }
                        target_cls = sole.clone();
                    }
                }
            }

            groups.push(RelocGroup {
                src_cls: cls.clone(),
                target_cls,
                stmts: g_stmts,
                fields: g_fields,
            });
        }

        cleared_clinit_classes.insert(cls.clone());
    }

    if groups.is_empty() {
        return false;
    }

    // Create synthetic leaf `Statics` / `StaticInits` class if needed
    let needs_statics = groups.iter().any(|g| g.target_cls == statics_obf);
    let mut updated_class_idx = class_idx;
    if needs_statics && !updated_class_idx.contains_key(statics_obf) {
        let new_idx = classes.len();
        classes.push(ClassFile {
            minor_version: 0,
            major_version: 49,
            constant_pool: ConstantPool {
                entries: Vec::new(),
            },
            access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::SUPER_OR_SYNCHRONIZED),
            this_class: statics_obf.to_string(),
            super_class: Some("java/lang/Object".to_string()),
            interfaces: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            source_file: None,
            signature: None,
            inner_classes: Vec::new(),
        });
        lifted_by_class.push(Vec::new());
        internal_classes.insert(statics_obf.to_string());
        resolver.classes.insert(
            statics_obf.to_string(),
            ResolvedClass {
                obf_name: statics_obf.to_string(),
                mapped_path: statics_ts_name.to_string(),
                ts_name: statics_ts_name.to_string(),
                provenance: "unscrambled scattered statics".to_string(),
            },
        );
        updated_class_idx.insert(statics_obf.to_string(), new_idx);
    }

    // Move `FieldInfo` declarations and build `(old_owner, old_name, desc) -> (new_owner, new_name)` remap.
    let mut field_remap: HashMap<StaticFieldKey, (String, String)> = HashMap::new();
    for g in &groups {
        let src_ci = updated_class_idx[&g.src_cls];
        let dst_ci = updated_class_idx[&g.target_cls];

        for fk in &g.fields {
            let Some(pos) = classes[src_ci]
                .fields
                .iter()
                .position(|f| f.access_flags.is_static() && f.name == fk.1 && f.descriptor == fk.2)
            else {
                continue;
            };
            let mut finfo = classes[src_ci].fields.remove(pos);
            let new_obf_name = format!("$r_{}_{}", fk.0.replace('/', "_"), fk.1);
            finfo.name = new_obf_name.clone();
            classes[dst_ci].fields.push(finfo);

            if let Some(orig_rf) = resolver.fields.get(fk).cloned() {
                let mut new_rf = orig_rf;
                new_rf.obf_owner = g.target_cls.clone();
                new_rf.obf_name = new_obf_name.clone();
                resolver.fields.insert(
                    (g.target_cls.clone(), new_obf_name.clone(), fk.2.clone()),
                    new_rf,
                );
            }
            if let Some(init_expr) = hoisted_field_inits.remove(fk) {
                hoisted_field_inits.insert(
                    (g.target_cls.clone(), new_obf_name.clone(), fk.2.clone()),
                    init_expr,
                );
            }
            field_remap.insert(fk.clone(), (g.target_cls.clone(), new_obf_name));
        }
    }

    // Clear moved `<clinit>` statements on source classes & append relocated statements onto targets.
    for src_cls in &cleared_clinit_classes {
        let src_ci = updated_class_idx[src_cls];
        if let Some(clinit) = lifted_by_class[src_ci]
            .iter_mut()
            .find(|m| m.method_name == "<clinit>")
            && let Some(b0) = clinit.blocks.first_mut()
        {
            b0.stmts.clear();
        }
    }

    for g in groups {
        let dst_ci = updated_class_idx[&g.target_cls];
        let has_clinit = lifted_by_class[dst_ci]
            .iter()
            .any(|m| m.method_name == "<clinit>");
        if !has_clinit {
            classes[dst_ci].methods.push(MethodInfo {
                access_flags: AccessFlags(AccessFlags::STATIC),
                name: "<clinit>".to_string(),
                descriptor: "()V".to_string(),
                code: Some(CodeAttribute {
                    max_stack: 0,
                    max_locals: 0,
                    raw_code: Vec::new(),
                    instructions: Vec::new(),
                    exception_table: Vec::new(),
                    line_numbers: Vec::new(),
                    local_variables: Vec::new(),
                }),
                exceptions: Vec::new(),
                signature: None,
            });
            lifted_by_class[dst_ci].push(IrMethod {
                class_name: g.target_cls.clone(),
                method_name: "<clinit>".to_string(),
                descriptor: "()V".to_string(),
                is_static: true,
                params: Vec::new(),
                return_type: ReturnType::Void,
                blocks: vec![IrBlock {
                    id: 0,
                    start_pc: 0,
                    stmts: Vec::new(),
                    terminator: IrTerminator::Return(None),
                    exception_edges: Vec::new(),
                    is_handler_entry: false,
                    handler_catch_type: None,
                }],
                locals: BTreeMap::new(),
                slot_names: BTreeMap::new(),
                slot_origins: BTreeMap::new(),
                stack_regs: BTreeMap::new(),
            });
            resolver.methods.insert(
                (
                    g.target_cls.clone(),
                    "<clinit>".to_string(),
                    "()V".to_string(),
                ),
                ResolvedMethod {
                    obf_owner: g.target_cls.clone(),
                    obf_name: "<clinit>".to_string(),
                    obf_descriptor: "()V".to_string(),
                    ts_name: "$clinit".to_string(),
                    target_class: None,
                    is_override: false,
                    is_jdk_override: false,
                    is_static: true,
                    fire_and_forget: false,
                    param_names: BTreeMap::new(),
                    local_names: BTreeMap::new(),
                    local_webs: Vec::new(),
                    provenance: format!("obf: {}.<clinit>()V", g.target_cls),
                },
            );
        }
        if let Some(clinit) = lifted_by_class[dst_ci]
            .iter_mut()
            .find(|m| m.method_name == "<clinit>")
            && let Some(b0) = clinit.blocks.first_mut()
        {
            b0.stmts.extend(g.stmts);
        }
    }

    // Rewrite every `GetStatic` / `PutStatic` / `PostIncStatic` across the entire JAR to use the
    // relocated owners & names.
    for class_irs in lifted_by_class.iter_mut() {
        for ir in class_irs.iter_mut() {
            for b in &mut ir.blocks {
                for s in &mut b.stmts {
                    remap_static_fields_stmt(s, &field_remap);
                }
                remap_static_fields_term(&mut b.terminator, &field_remap);
            }
        }
    }
    for expr in hoisted_field_inits.values_mut() {
        remap_static_fields_expr(expr, &field_remap);
    }

    *hierarchy = ClassHierarchy::from_classes(classes);
    classes_with_clinit.clear();
    true
}

fn collect_all_static_field_refs_method(m: &IrMethod, out: &mut HashSet<StaticFieldKey>) {
    for b in &m.blocks {
        for s in &b.stmts {
            match s {
                IrStmt::PutStatic { field, value } => {
                    out.insert((
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    ));
                    collect_all_static_field_refs_expr(value, out);
                }
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::Expr(value)
                | IrStmt::MonitorEnter(value)
                | IrStmt::MonitorExit(value) => collect_all_static_field_refs_expr(value, out),
                IrStmt::ArrayStore {
                    array,
                    index,
                    value,
                    ..
                } => {
                    collect_all_static_field_refs_expr(array, out);
                    collect_all_static_field_refs_expr(index, out);
                    collect_all_static_field_refs_expr(value, out);
                }
                IrStmt::PutField {
                    receiver, value, ..
                } => {
                    collect_all_static_field_refs_expr(receiver, out);
                    collect_all_static_field_refs_expr(value, out);
                }
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => collect_all_static_field_refs_cond(cond, out),
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => collect_all_static_field_refs_expr(expr, out),
            _ => {}
        }
    }
}

fn collect_all_static_field_refs_expr(e: &IrExpr, out: &mut HashSet<StaticFieldKey>) {
    match e {
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            out.insert((
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ));
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_all_static_field_refs_expr(lhs, out);
            collect_all_static_field_refs_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => collect_all_static_field_refs_expr(operand, out),
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_all_static_field_refs_expr(array, out);
            collect_all_static_field_refs_expr(index, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_all_static_field_refs_expr(r, out);
            }
            for a in args {
                collect_all_static_field_refs_expr(a, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_all_static_field_refs_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_all_static_field_refs_cond(cond, out);
            collect_all_static_field_refs_expr(then_expr, out);
            collect_all_static_field_refs_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_all_static_field_refs_cond(c: &IrCondition, out: &mut HashSet<StaticFieldKey>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_all_static_field_refs_expr(lhs, out);
            collect_all_static_field_refs_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_all_static_field_refs_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_all_static_field_refs_cond(a, out);
            collect_all_static_field_refs_cond(b, out);
        }
    }
}

fn remap_member_ref(field: &mut MemberRef, remap: &HashMap<StaticFieldKey, (String, String)>) {
    let key = (
        field.owner.clone(),
        field.name.clone(),
        field.descriptor.clone(),
    );
    if let Some((new_owner, new_name)) = remap.get(&key) {
        field.owner = new_owner.clone();
        field.name = new_name.clone();
    }
}

fn remap_static_fields_expr(e: &mut IrExpr, remap: &HashMap<StaticFieldKey, (String, String)>) {
    match e {
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            remap_member_ref(field, remap);
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            remap_static_fields_expr(lhs, remap);
            remap_static_fields_expr(rhs, remap);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => remap_static_fields_expr(operand, remap),
        IrExpr::ArrayLoad { array, index, .. } => {
            remap_static_fields_expr(array, remap);
            remap_static_fields_expr(index, remap);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                remap_static_fields_expr(r, remap);
            }
            for a in args.iter_mut() {
                remap_static_fields_expr(a, remap);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args.iter_mut() {
                remap_static_fields_expr(a, remap);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            remap_static_fields_cond(cond, remap);
            remap_static_fields_expr(then_expr, remap);
            remap_static_fields_expr(else_expr, remap);
        }
        _ => {}
    }
}

fn remap_static_fields_cond(
    c: &mut IrCondition,
    remap: &HashMap<StaticFieldKey, (String, String)>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            remap_static_fields_expr(lhs, remap);
            remap_static_fields_expr(rhs, remap);
        }
        IrCondition::IsNull { expr, .. } => remap_static_fields_expr(expr, remap),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            remap_static_fields_cond(a, remap);
            remap_static_fields_cond(b, remap);
        }
    }
}

fn remap_static_fields_stmt(s: &mut IrStmt, remap: &HashMap<StaticFieldKey, (String, String)>) {
    match s {
        IrStmt::PutStatic { field, value } => {
            remap_member_ref(field, remap);
            remap_static_fields_expr(value, remap);
        }
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => remap_static_fields_expr(value, remap),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            remap_static_fields_expr(array, remap);
            remap_static_fields_expr(index, remap);
            remap_static_fields_expr(value, remap);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            remap_static_fields_expr(receiver, remap);
            remap_static_fields_expr(value, remap);
        }
    }
}

fn remap_static_fields_term(
    t: &mut IrTerminator,
    remap: &HashMap<StaticFieldKey, (String, String)>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => remap_static_fields_cond(cond, remap),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => remap_static_fields_expr(expr, remap),
        _ => {}
    }
}

struct ClinitReach {
    dependencies: HashSet<String>,
    references_self: bool,
    methods: HashSet<MethodKey>,
}

type ClinitCall = (InvokeKind, String, String, String);
type HoistedCalls = HashMap<String, Vec<ClinitCall>>;

/// A constructor can observe its caller's partly initialized statics. Moving that whole
/// sequence to module load is safe only when it cannot observe or change outside state.
fn clinit_effects_are_local<'a>(
    root: &str,
    dependencies: &HashSet<String>,
    methods: impl Iterator<Item = &'a MethodKey>,
    method_index: &HashMap<MethodKey, &IrMethod>,
    native_methods: &HashSet<MethodKey>,
    hoisted_fields: &HashMap<StaticFieldKey, IrExpr>,
) -> bool {
    let fresh_arrays: HashSet<(&str, &str)> = hoisted_fields
        .iter()
        .filter(|((owner, _, _), expr)| {
            owner == root && matches!(expr, IrExpr::NewArray { .. } | IrExpr::ArrayInit { .. })
        })
        .map(|((_, name, desc), _)| (name.as_str(), desc.as_str()))
        .collect();
    let is_fresh_array = |field: &MemberRef| {
        field.owner == root
            && fresh_arrays.contains(&(field.name.as_str(), field.descriptor.as_str()))
    };
    let known_method = |owner: &str, name: &str, desc: &str| {
        let key = (owner.to_string(), name.to_string(), desc.to_string());
        method_index.contains_key(&key) && !native_methods.contains(&key)
    };
    let local_expr = |expr: &IrExpr, in_ctor: bool| {
        let mut local = true;
        lazarus_ir::temps::visit_exprs_pub(expr, &mut |e| {
            local &= match e {
                IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
                    field.owner == root
                }
                IrExpr::PostIncField { receiver, .. } => {
                    in_ctor && matches!(receiver.as_ref(), IrExpr::This(_))
                }
                IrExpr::Invoke { kind, method, .. } => match kind {
                    InvokeKind::Special if method.owner == "java/lang/Object" => {
                        method.name == "<init>" && method.descriptor == "()V"
                    }
                    InvokeKind::Static
                        if matches!(
                            method.owner.as_str(),
                            "java/lang/Math" | "java/lang/StrictMath"
                        ) =>
                    {
                        matches!(method.name.as_str(), "sin" | "cos") && method.descriptor == "(D)D"
                    }
                    InvokeKind::Special | InvokeKind::Static => {
                        known_method(&method.owner, &method.name, &method.descriptor)
                    }
                    _ => false,
                },
                IrExpr::NewObject {
                    class, ctor_desc, ..
                } => known_method(class, "<init>", ctor_desc),
                IrExpr::Alloc(_)
                | IrExpr::ClassConst(_)
                | IrExpr::CheckCast { .. }
                | IrExpr::NewExternal { .. }
                | IrExpr::StringConcat(_) => false,
                _ => true,
            };
        });
        local
    };
    for ((owner, _, _), expr) in hoisted_fields {
        if (owner == root || dependencies.contains(owner)) && !local_expr(expr, false) {
            return false;
        }
    }
    for method in methods {
        let Some(ir) = method_index.get(method) else {
            return false;
        };
        let in_ctor = ir.method_name == "<init>";
        for block in &ir.blocks {
            if matches!(block.terminator, IrTerminator::Throw(_)) {
                return false;
            }
            for stmt in &block.stmts {
                let local = match stmt {
                    IrStmt::PutStatic { field, .. } => {
                        field.owner == root && !is_fresh_array(field)
                    }
                    IrStmt::PutField { receiver, .. } => {
                        in_ctor && matches!(receiver, IrExpr::This(_))
                    }
                    IrStmt::ArrayStore { array, .. } => matches!(
                        array, IrExpr::GetStatic { field, .. } if is_fresh_array(field)
                    ),
                    IrStmt::MonitorEnter(_) | IrStmt::MonitorExit(_) => false,
                    _ => true,
                };
                if !local
                    || !fields::stmt_exprs(stmt)
                        .into_iter()
                        .all(|e| local_expr(e, in_ctor))
                {
                    return false;
                }
            }
            if !fields::term_exprs(&block.terminator)
                .into_iter()
                .all(|e| local_expr(e, in_ctor))
            {
                return false;
            }
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn compute_clinit_def_deps(
    root_cls: &str,
    classes: &[ClassFile],
    method_index: &HashMap<MethodKey, &IrMethod>,
    clinit_by_class: &HashMap<&str, &IrMethod>,
    methods_by_sig: &HashMap<(&str, &str), Vec<&IrMethod>>,
    ancestors_of: &HashMap<&str, HashSet<String>>,
    hoisted_deps_by_class: &HashMap<String, HashSet<String>>,
    mutable_accesses: &HashMap<MethodKey, HashSet<String>>,
    hierarchy: &ClassHierarchy,
    internal_classes: &BTreeSet<String>,
    definitions: Option<(&HashSet<String>, &HoistedCalls)>,
) -> Option<ClinitReach> {
    let class_by_name: HashMap<&str, &ClassFile> = classes
        .iter()
        .map(|cf| (cf.this_class.as_str(), cf))
        .collect();

    let mut touched_classes: HashSet<String> = HashSet::new();
    let mut visited_methods: HashSet<MethodKey> = HashSet::new();
    let mut class_q: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    let mut method_q: std::collections::VecDeque<MethodKey> = std::collections::VecDeque::new();
    let mut other_refs_self = false;

    // Seed with `root_cls` superclass, hoisted static inits, and `root_cls.<clinit>`.
    if let Some(cf) = class_by_name.get(root_cls)
        && let Some(sup) = &cf.super_class
        && internal_classes.contains(sup)
        && sup != root_cls
        && touched_classes.insert(sup.clone())
    {
        class_q.push_back(sup.clone());
    }
    if let Some(hdeps) = hoisted_deps_by_class.get(root_cls) {
        for d in hdeps {
            if d != root_cls && touched_classes.insert(d.clone()) {
                class_q.push_back(d.clone());
            }
        }
    }
    if let Some((first, _)) = definitions {
        for dep in first {
            if touched_classes.insert(dep.clone()) {
                class_q.push_back(dep.clone());
            }
        }
        // Its field initializers still run inside the class body.
        class_q.push_back(root_cls.to_string());
    } else if clinit_by_class.contains_key(root_cls) {
        let mk = (
            root_cls.to_string(),
            "<clinit>".to_string(),
            "()V".to_string(),
        );
        if visited_methods.insert(mk.clone()) {
            method_q.push_back(mk);
        }
    }

    while !class_q.is_empty() || !method_q.is_empty() {
        while let Some(cls) = class_q.pop_front() {
            if let Some(cf) = class_by_name.get(cls.as_str())
                && let Some(sup) = &cf.super_class
                && internal_classes.contains(sup)
            {
                if sup == root_cls {
                    other_refs_self = true;
                } else if touched_classes.insert(sup.clone()) {
                    class_q.push_back(sup.clone());
                }
            }
            if let Some(hdeps) = hoisted_deps_by_class.get(&cls) {
                for d in hdeps {
                    if d == root_cls {
                        other_refs_self = true;
                    } else if touched_classes.insert(d.clone()) {
                        class_q.push_back(d.clone());
                    }
                }
            }
            if let Some((_, hoisted_calls)) = definitions
                && let Some(calls) = hoisted_calls.get(&cls)
            {
                // The hoister can extract object creation from <clinit> or <init>. Follow
                // the removed constructor bodies as well, including nested field initializers.
                for (kind, owner, name, desc) in calls {
                    if *kind != InvokeKind::Special || name != "<init>" {
                        return None;
                    }
                    if owner == root_cls && cls != root_cls {
                        other_refs_self = true;
                    }
                    let key = (owner.clone(), name.clone(), desc.clone());
                    if !method_index.contains_key(&key) {
                        return None;
                    } else if visited_methods.insert(key.clone()) {
                        method_q.push_back(key);
                    }
                }
            }
            if cls != root_cls && clinit_by_class.contains_key(cls.as_str()) {
                let mk = (cls.clone(), "<clinit>".to_string(), "()V".to_string());
                if visited_methods.insert(mk.clone()) {
                    method_q.push_back(mk);
                }
            }
        }

        if let Some(mk) = method_q.pop_front() {
            let Some(&ir) = method_index.get(&mk) else {
                continue;
            };
            if mutable_accesses
                .get(&mk)
                .is_some_and(|owners| owners.iter().any(|o| o != root_cls))
            {
                return None;
            }
            let mut mdeps = HashSet::new();
            collect_method_value_deps(ir, internal_classes, &mut mdeps);
            for d in mdeps {
                if d == root_cls {
                    if mk.0 != root_cls {
                        other_refs_self = true;
                    }
                } else if touched_classes.insert(d.clone()) {
                    class_q.push_back(d);
                }
            }

            let mut calls: Vec<(InvokeKind, String, String, String)> = Vec::new();
            collect_method_direct_calls(ir, &mut calls);
            for (kind, owner, name, desc) in calls {
                if !internal_classes.contains(&owner) {
                    if invokes_jdk_callback(&owner, &name, &desc) {
                        return None;
                    }
                    continue;
                }
                if owner == root_cls && mk.0 != root_cls {
                    other_refs_self = true;
                } else if owner != root_cls && touched_classes.insert(owner.clone()) {
                    class_q.push_back(owner.clone());
                }

                match kind {
                    InvokeKind::Static | InvokeKind::Special => {
                        let mut cur = Some(owner.as_str());
                        while let Some(c) = cur {
                            let target = (c.to_string(), name.clone(), desc.clone());
                            if method_index.contains_key(&target) {
                                if c == root_cls && mk.0 != root_cls {
                                    other_refs_self = true;
                                } else if c != root_cls && touched_classes.insert(c.to_string()) {
                                    class_q.push_back(c.to_string());
                                }
                                if visited_methods.insert(target.clone()) {
                                    method_q.push_back(target);
                                }
                                break;
                            }
                            cur = hierarchy.superclass(c);
                        }
                    }
                    InvokeKind::Virtual | InvokeKind::Interface => {
                        if let Some(impls) = methods_by_sig.get(&(name.as_str(), desc.as_str())) {
                            for impl_ir in impls {
                                let matches = impl_ir.class_name == owner
                                    || ancestors_of
                                        .get(impl_ir.class_name.as_str())
                                        .is_some_and(|ancs| ancs.contains(&owner))
                                    || ancestors_of
                                        .get(owner.as_str())
                                        .is_some_and(|ancs| ancs.contains(&impl_ir.class_name));
                                if matches {
                                    let target = (
                                        impl_ir.class_name.clone(),
                                        impl_ir.method_name.clone(),
                                        impl_ir.descriptor.clone(),
                                    );
                                    if impl_ir.class_name == root_cls && mk.0 != root_cls {
                                        other_refs_self = true;
                                    } else if impl_ir.class_name != root_cls
                                        && touched_classes.insert(impl_ir.class_name.clone())
                                    {
                                        class_q.push_back(impl_ir.class_name.clone());
                                    }
                                    if visited_methods.insert(target.clone()) {
                                        method_q.push_back(target);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Some(ClinitReach {
        dependencies: touched_classes,
        references_self: other_refs_self,
        methods: if other_refs_self || definitions.is_some() {
            visited_methods
        } else {
            HashSet::new()
        },
    })
}

/// Synchronous calls back into Java from library bodies outside the initializer's IR.
/// Sorting an object uses Comparator.compare or Comparable.compareTo even under type erasure.
fn invokes_jdk_callback(owner: &str, name: &str, desc: &str) -> bool {
    match (owner, name) {
        ("java/util/Arrays", "sort") => desc.starts_with("([Ljava/lang/Object;"),
        ("java/util/Collections" | "java/util/List", "sort") => true,
        ("java/security/AccessController", "doPrivileged") => true,
        _ => false,
    }
}

fn collect_method_direct_calls(m: &IrMethod, out: &mut Vec<(InvokeKind, String, String, String)>) {
    for b in &m.blocks {
        for s in &b.stmts {
            match s {
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::PutStatic { value, .. }
                | IrStmt::Expr(value)
                | IrStmt::MonitorEnter(value)
                | IrStmt::MonitorExit(value) => collect_expr_direct_calls(value, out),
                IrStmt::ArrayStore {
                    array,
                    index,
                    value,
                    ..
                } => {
                    collect_expr_direct_calls(array, out);
                    collect_expr_direct_calls(index, out);
                    collect_expr_direct_calls(value, out);
                }
                IrStmt::PutField {
                    receiver, value, ..
                } => {
                    collect_expr_direct_calls(receiver, out);
                    collect_expr_direct_calls(value, out);
                }
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => collect_cond_direct_calls(cond, out),
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => collect_expr_direct_calls(expr, out),
            _ => {}
        }
    }
}

fn collect_expr_direct_calls(e: &IrExpr, out: &mut Vec<(InvokeKind, String, String, String)>) {
    match e {
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if let Some(r) = receiver {
                collect_expr_direct_calls(r, out);
            }
            for a in args {
                collect_expr_direct_calls(a, out);
            }
            out.push((
                *kind,
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            ));
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            for a in args {
                collect_expr_direct_calls(a, out);
            }
            out.push((
                InvokeKind::Special,
                class.clone(),
                "<init>".to_string(),
                ctor_desc.clone(),
            ));
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_expr_direct_calls(lhs, out);
            collect_expr_direct_calls(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => collect_expr_direct_calls(operand, out),
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_expr_direct_calls(array, out);
            collect_expr_direct_calls(index, out);
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_expr_direct_calls(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_cond_direct_calls(cond, out);
            collect_expr_direct_calls(then_expr, out);
            collect_expr_direct_calls(else_expr, out);
        }
        _ => {}
    }
}

fn collect_cond_direct_calls(c: &IrCondition, out: &mut Vec<(InvokeKind, String, String, String)>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_expr_direct_calls(lhs, out);
            collect_expr_direct_calls(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_expr_direct_calls(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_cond_direct_calls(a, out);
            collect_cond_direct_calls(b, out);
        }
    }
}

/// For any class already proven TDZ-safe in `native_static_blocks`, if its entire `<clinit>` is a
/// single basic block of unique `PutStatic` assignments to `cf.this_class` whose RHS expressions
/// are cleanly representable by `emit_hoisted_field_init` (and any self-`GetStatic` references a
/// strictly earlier-declared static field), hoists all of them directly onto the static field
/// declarations and removes the empty `static { ... }` block.
#[allow(clippy::too_many_arguments)]
fn hoist_promoted_static_field_inits(
    classes: &mut [ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    internal_classes: &BTreeSet<String>,
    classes_with_clinit: &BTreeSet<String>,
    native_static_blocks: &mut BTreeSet<String>,
    after_class: &BTreeSet<String>,
    async_methods: &BTreeSet<MethodKey>,
    native_ctors: &HashSet<(String, String)>,
    hoisted_field_inits: &mut HashMap<StaticFieldKey, IrExpr>,
) {
    let static_free_ctors = lazarus_ir::find_static_free_ctors(classes, lifted_by_class);
    for (cf, class_irs) in classes.iter_mut().zip(lifted_by_class) {
        // These initializers need their exported class binding before invoking other methods.
        if !native_static_blocks.contains(&cf.this_class) || after_class.contains(&cf.this_class) {
            continue;
        }
        let Some(clinit) = class_irs.iter_mut().find(|m| m.method_name == "<clinit>") else {
            native_static_blocks.remove(&cf.this_class);
            continue;
        };
        if clinit.blocks.is_empty() || !clinit.blocks[0].exception_edges.is_empty() {
            continue;
        }
        let entry_id = clinit.blocks[0].id;
        let entry_is_loop_target = clinit.blocks.iter().any(|b| {
            b.terminator.successors().into_iter().any(|s| s == entry_id)
                || b.exception_edges
                    .iter()
                    .any(|e| e.handler_block == entry_id)
        });
        if entry_is_loop_target {
            continue;
        }

        // Count writes to each static field of `cf` across the entire `<clinit>` so a leading
        // prefix store is never hoisted if later code in `<clinit>` overwrites the same field.
        let mut clinit_writes: HashMap<(String, String), usize> = HashMap::new();
        for b in &clinit.blocks {
            for st in &b.stmts {
                if let IrStmt::PutStatic { field, .. } = st
                    && field.owner == cf.this_class
                {
                    *clinit_writes
                        .entry((field.name.clone(), field.descriptor.clone()))
                        .or_default() += 1;
                }
                for e in lazarus_ir::temps::stmt_exprs(st) {
                    lazarus_ir::temps::visit_exprs_pub(e, &mut |x| {
                        if let IrExpr::PostIncStatic { field, .. } = x
                            && field.owner == cf.this_class
                        {
                            *clinit_writes
                                .entry((field.name.clone(), field.descriptor.clone()))
                                .or_default() += 2;
                        }
                    });
                }
            }
        }

        let owner = cf.this_class.as_str();
        let instance_inits_quiet = cf
            .fields
            .iter()
            .filter(|f| !f.access_flags.is_static())
            .filter_map(|f| {
                hoisted_field_inits.get(&(
                    cf.this_class.clone(),
                    f.name.clone(),
                    f.descriptor.clone(),
                ))
            })
            .all(|e| {
                let mut ok = true;
                lazarus_ir::temps::visit_exprs_pub(e, &mut |x| {
                    if let IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } = x
                        && field.owner == owner
                    {
                        ok = false;
                    }
                });
                ok
            });

        let declared_statics: HashSet<(String, String)> = cf
            .fields
            .iter()
            .filter(|f| f.access_flags.is_static())
            .map(|f| (f.name.clone(), f.descriptor.clone()))
            .collect();

        let is_single_return = clinit.blocks.len() == 1
            && matches!(clinit.blocks[0].terminator, IrTerminator::Return(None));
        let b0 = &mut clinit.blocks[0];
        // Fields already hoisted before this pass are always initialized before any `<clinit>` stmt
        let mut seen: HashSet<StaticFieldKey> = hoisted_field_inits
            .keys()
            .filter(|(owner, _, _)| owner == &cf.this_class)
            .cloned()
            .collect();
        let mut initialized_earlier: HashSet<(String, String)> = seen
            .iter()
            .map(|(_, n, d)| (n.clone(), d.clone()))
            .collect();
        let initialized_before_pass = initialized_earlier.clone();
        let mut pending: Vec<(StaticFieldKey, IrExpr)> = Vec::new();

        for st in &b0.stmts {
            let IrStmt::PutStatic { field, value } = st else {
                break;
            };
            if field.owner != cf.this_class {
                break;
            }
            let nd = (field.name.clone(), field.descriptor.clone());
            if !declared_statics.contains(&nd) || clinit_writes.get(&nd) != Some(&1) {
                break;
            }
            let key = (
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            );
            if !seen.insert(key.clone()) {
                break;
            }
            if !expr_is_post_hoistable(
                value,
                &cf.this_class,
                &field.descriptor,
                &initialized_earlier,
                internal_classes,
                classes_with_clinit,
                async_methods,
                native_ctors,
                &static_free_ctors,
                instance_inits_quiet,
            ) {
                break;
            }
            initialized_earlier.insert(nd);
            pending.push((key, value.clone()));
        }

        if !pending.is_empty() {
            // Reorder the static fields inside `cf.fields` to match `<clinit>` execution order so
            // self-aliases like `field_1798 = Class.field_1802` always see `field_1802` declared
            // and initialized strictly earlier. Fields hoisted by the earlier pure-constant pass
            // count as initialized before every `<clinit>` statement, which holds in TypeScript
            // only if they are also declared first, so they rank ahead of `pending`. The order is
            // left alone unless some initializer reads a static declared after its own field.
            let decl_index: HashMap<(String, String), usize> = cf
                .fields
                .iter()
                .enumerate()
                .map(|(i, f)| ((f.name.clone(), f.descriptor.clone()), i))
                .collect();
            let reads_later_field = pending.iter().any(|((_, n, d), value)| {
                let own = decl_index
                    .get(&(n.clone(), d.clone()))
                    .copied()
                    .unwrap_or(0);
                let mut reads = HashSet::new();
                collect_self_static_reads_expr(value, &cf.this_class, &mut reads);
                reads.iter().any(|(_, rn, rd)| {
                    decl_index
                        .get(&(rn.clone(), rd.clone()))
                        .is_some_and(|&i| i > own)
                })
            });
            let touches_lazy_clinit = pending.iter().any(|(_, value)| {
                let mut touches = false;
                lazarus_ir::temps::visit_exprs_pub(value, &mut |x| {
                    if let IrExpr::GetStatic { field, .. } = x
                        && field.owner != cf.this_class
                        && classes_with_clinit.contains(&field.owner)
                    {
                        touches = true;
                    }
                });
                touches
            });
            if reads_later_field || touches_lazy_clinit {
                let mut pending_rank: HashMap<(String, String), usize> = HashMap::new();
                for f in cf.fields.iter().filter(|f| f.access_flags.is_static()) {
                    let nd = (f.name.clone(), f.descriptor.clone());
                    if initialized_before_pass.contains(&nd) {
                        let rank = pending_rank.len();
                        pending_rank.insert(nd, rank);
                    }
                }
                for ((_, n, d), _) in &pending {
                    let rank = pending_rank.len();
                    pending_rank.insert((n.clone(), d.clone()), rank);
                }
                let mut slots: Vec<usize> = Vec::new();
                let mut ordered_fields: Vec<(usize, FieldInfo)> = Vec::new();
                for (fi, f) in cf.fields.iter().enumerate() {
                    if f.access_flags.is_static()
                        && let Some(&rank) =
                            pending_rank.get(&(f.name.clone(), f.descriptor.clone()))
                    {
                        slots.push(fi);
                        ordered_fields.push((rank, f.clone()));
                    }
                }
                ordered_fields.sort_by_key(|(rank, _)| *rank);
                for (slot, (_, finfo)) in slots.into_iter().zip(ordered_fields.into_iter()) {
                    cf.fields[slot] = finfo;
                }
            }

            let count = pending.len();
            for (k, v) in pending {
                hoisted_field_inits.insert(k, v);
            }
            b0.stmts.drain(..count);
            if is_single_return && b0.stmts.is_empty() {
                native_static_blocks.remove(&cf.this_class);
            }
        }
    }
}

fn static_invoke_hoistable_arg(e: &IrExpr) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_) => true,
        IrExpr::NewArray { length, .. } => {
            matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            class.starts_with("$Struct_")
                && ((ctor_desc == "()V" && args.is_empty())
                    || (ctor_desc == "(I)V" && matches!(args.as_slice(), [IrExpr::IntConst(_)])))
        }
        IrExpr::ArrayInit { elements, .. } => elements.iter().all(static_invoke_hoistable_arg),
        _ => false,
    }
}

fn post_hoistable_arg(
    e: &IrExpr,
    owner: &str,
    expected_is_bool: Option<bool>,
    allow_bool_static: bool,
    initialized_earlier: &HashSet<(String, String)>,
    internal_classes: &BTreeSet<String>,
) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_) => true,
        IrExpr::NewArray { length, .. } => {
            matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            class.starts_with("$Struct_")
                && ((ctor_desc == "()V" && args.is_empty())
                    || (ctor_desc == "(I)V" && matches!(args.as_slice(), [IrExpr::IntConst(_)])))
        }
        IrExpr::ArrayInit { elem, elements } => {
            let elem_allow_bool = !matches!(elem, ArrayElemType::Boolean);
            elements.iter().all(|el| {
                post_hoistable_arg(
                    el,
                    owner,
                    None,
                    elem_allow_bool,
                    initialized_earlier,
                    internal_classes,
                )
            })
        }
        IrExpr::GetStatic { field, .. } => {
            let is_bool = field.descriptor == "Z";
            if (!allow_bool_static && is_bool)
                || expected_is_bool.is_some_and(|want| want != is_bool)
            {
                return false;
            }
            if field.owner == owner {
                initialized_earlier.contains(&(field.name.clone(), field.descriptor.clone()))
            } else {
                // `owner` is already promoted to a native `static { ... }` block (`!after_class`),
                // so every cross-class dependency (including lazy classes) is already ordered
                // before `owner` and cannot cycle back to `owner`.
                internal_classes.contains(&field.owner)
            }
        }
        _ => false,
    }
}

#[allow(clippy::too_many_arguments)]
fn expr_is_post_hoistable(
    e: &IrExpr,
    owner: &str,
    expected_desc: &str,
    initialized_earlier: &HashSet<(String, String)>,
    internal_classes: &BTreeSet<String>,
    classes_with_clinit: &BTreeSet<String>,
    async_methods: &BTreeSet<MethodKey>,
    native_ctors: &HashSet<(String, String)>,
    static_free_ctors: &HashSet<(String, String)>,
    instance_inits_quiet: bool,
) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_) => true,
        IrExpr::NewArray { length, .. } => {
            matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
        }
        IrExpr::MultiANewArray { dims, .. } => dims
            .iter()
            .all(|d| matches!(d, IrExpr::IntConst(n) if *n >= 0)),
        IrExpr::ArrayInit { elem, elements } => {
            let elem_allow_bool = !matches!(elem, ArrayElemType::Boolean);
            elements.iter().all(|el| {
                post_hoistable_arg(
                    el,
                    owner,
                    None,
                    elem_allow_bool,
                    initialized_earlier,
                    internal_classes,
                )
            })
        }
        IrExpr::NewExternal { class, args, .. } => {
            matches!(
                class.as_str(),
                "java/util/Random"
                    | "java/util/Hashtable"
                    | "java/awt/Color"
                    | "java/awt/Font"
                    | "java/math/BigInteger"
            ) && args.iter().all(|a| {
                matches!(
                    a,
                    IrExpr::IntConst(_)
                        | IrExpr::LongConst(_)
                        | IrExpr::FloatConst(_)
                        | IrExpr::DoubleConst(_)
                        | IrExpr::StringConst(_)
                )
            })
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            let key = (class.clone(), ctor_desc.clone());
            let ctor_ok = native_ctors.contains(&key)
                && (class != owner || (static_free_ctors.contains(&key) && instance_inits_quiet));
            if !ctor_ok {
                return false;
            }
            let param_fts = parse_method_descriptor(ctor_desc)
                .map(|md| md.params)
                .unwrap_or_default();
            args.iter().enumerate().all(|(idx, a)| {
                let expected_is_bool = param_fts
                    .get(idx)
                    .map(|pft| matches!(pft, FieldType::Base(BaseType::Boolean)));
                post_hoistable_arg(
                    a,
                    owner,
                    expected_is_bool,
                    true,
                    initialized_earlier,
                    internal_classes,
                )
            })
        }
        IrExpr::Invoke {
            kind: InvokeKind::Static,
            method,
            args,
            ..
        } => {
            if !internal_classes.contains(&method.owner) {
                let allowed_jdk_static = matches!(
                    (method.owner.as_str(), method.name.as_str()),
                    ("java/util/Calendar", "getInstance")
                        | ("java/util/TimeZone", "getTimeZone")
                        | ("java/lang/Integer", "valueOf")
                        | ("java/lang/Long", "valueOf")
                        | ("java/lang/Float", "valueOf")
                        | ("java/lang/Double", "valueOf")
                );
                if !allowed_jdk_static {
                    return false;
                }
                return args.iter().all(|a| {
                    expr_is_post_hoistable(
                        a,
                        owner,
                        "Ljava/lang/Object;",
                        initialized_earlier,
                        internal_classes,
                        classes_with_clinit,
                        async_methods,
                        native_ctors,
                        static_free_ctors,
                        instance_inits_quiet,
                    )
                });
            }
            if method.owner == owner {
                return false;
            }
            let mkey = (
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            );
            if async_methods.contains(&mkey) {
                return false;
            }
            // Ensure boolean vs number TS type matches the target field
            let ret_is_bool = method.descriptor.ends_with(")Z");
            let dst_is_bool = expected_desc == "Z";
            if ret_is_bool != dst_is_bool {
                return false;
            }
            args.iter().all(static_invoke_hoistable_arg)
        }
        IrExpr::GetStatic { field, .. } => {
            if field.descriptor != expected_desc {
                return false;
            }
            if field.owner == owner {
                initialized_earlier.contains(&(field.name.clone(), field.descriptor.clone()))
            } else {
                internal_classes.contains(&field.owner)
                    && !classes_with_clinit.contains(&field.owner)
            }
        }
        _ => false,
    }
}

fn topological_class_order<'a>(
    classes: &'a [ClassFile],
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    hoisted_field_inits: &HashMap<(String, String, String), IrExpr>,
    eval_first: &BTreeSet<(String, String)>,
) -> Vec<&'a ClassFile> {
    let by_name: HashMap<&str, &'a ClassFile> = classes
        .iter()
        .map(|cf| (cf.this_class.as_str(), cf))
        .collect();
    let mut deps: HashMap<&str, BTreeSet<&str>> = HashMap::new();
    let mut rdeps: HashMap<&str, Vec<&str>> = HashMap::new();
    for cf in classes {
        deps.entry(cf.this_class.as_str()).or_default();
        if let Some(sup) = &cf.super_class
            && internal_classes.contains(sup)
            && sup != &cf.this_class
            && let Some(sup_cf) = by_name.get(sup.as_str())
        {
            if deps
                .entry(cf.this_class.as_str())
                .or_default()
                .insert(sup_cf.this_class.as_str())
            {
                rdeps
                    .entry(sup_cf.this_class.as_str())
                    .or_default()
                    .push(cf.this_class.as_str());
            }
        }
    }
    // Also ensure any class instantiated or statically read in a hoisted static field initializer
    // evaluates first.
    for ((owner, _, _), expr) in hoisted_field_inits {
        let mut targets: Vec<String> = Vec::new();
        lazarus_ir::temps::visit_exprs_pub(expr, &mut |x| match x {
            IrExpr::NewObject { class: target, .. } => targets.push(target.clone()),
            IrExpr::GetStatic { field, .. } => targets.push(field.owner.clone()),
            IrExpr::Invoke {
                kind: InvokeKind::Static,
                method,
                ..
            } => targets.push(method.owner.clone()),
            _ => {}
        });
        for target in &targets {
            if internal_classes.contains(target)
                && target != owner
                && let (Some(owner_cf), Some(target_cf)) =
                    (by_name.get(owner.as_str()), by_name.get(target.as_str()))
                && deps
                    .entry(owner_cf.this_class.as_str())
                    .or_default()
                    .insert(target_cf.this_class.as_str())
            {
                rdeps
                    .entry(target_cf.this_class.as_str())
                    .or_default()
                    .push(owner_cf.this_class.as_str());
            }
        }
    }

    // Whatever runs while a class is being defined needs these to be defined already.
    for (owner, target) in eval_first {
        if let (Some(owner_cf), Some(target_cf)) =
            (by_name.get(owner.as_str()), by_name.get(target.as_str()))
            && deps
                .entry(owner_cf.this_class.as_str())
                .or_default()
                .insert(target_cf.this_class.as_str())
        {
            rdeps
                .entry(target_cf.this_class.as_str())
                .or_default()
                .push(owner_cf.this_class.as_str());
        }
    }

    let mut in_degree: HashMap<&str, usize> = deps.iter().map(|(&k, v)| (k, v.len())).collect();
    let mut ready: BTreeSet<(String, &str)> = BTreeSet::new();
    for (&name, &deg) in &in_degree {
        if deg == 0 {
            let ts = resolver.classes[name].ts_name.clone();
            ready.insert((ts, name));
        }
    }

    let mut ordered: Vec<&'a ClassFile> = Vec::with_capacity(classes.len());
    let mut emitted: HashSet<&str> = HashSet::with_capacity(classes.len());
    while let Some((_, name)) = ready.pop_first() {
        if !emitted.insert(name) {
            continue;
        }
        ordered.push(by_name[name]);
        if let Some(children) = rdeps.get(name) {
            for &child in children {
                if let Some(deg) = in_degree.get_mut(child) {
                    *deg = deg.saturating_sub(1);
                    if *deg == 0 {
                        let ts = resolver.classes[child].ts_name.clone();
                        ready.insert((ts, child));
                    }
                }
            }
        }
    }
    // Fallback for any remaining class (only possible if a non-inheritance cycle existed)
    for cf in classes {
        if emitted.insert(cf.this_class.as_str()) {
            ordered.push(cf);
        }
    }
    ordered
}

#[allow(clippy::too_many_arguments)]
fn write_boot_files(
    out_dir: &Path,
    src_dir: &Path,
    applet_ts_name: &str,
    delegate: Option<[String; 5]>,
    applet_tunes: Option<&AppletTunes>,
    init_method_name: &str,
    init_is_native: bool,
    wasm: bool,
    rev_label: Option<&str>,
    page_title: &str,
    signlink_audio: Option<&SignlinkBridgeRef>,
    provide_signlink: Option<&ProvideSignlinkRef>,
    tables: &[&str],
    resource_names: &[String],
    uses_jogl: bool,
    uses_bzip2_wasm: bool,
    uses_inflate_wasm: bool,
    uses_whirlpool_wasm: bool,
    uses_image_wasm: bool,
    jni_libraries: &[&vendor::JniLibrary],
    script_libraries: &[&vendor::ScriptLibrary],
    loader_applet_provider: Option<(&str, &str)>,
) -> Result<()> {
    let storage_ns = rev_label.unwrap_or("default");
    let mut extra_imports = String::new();
    let mut extra_cfg = String::new();
    let mut internal_imports: BTreeSet<String> = BTreeSet::new();
    internal_imports.insert(applet_ts_name.to_string());

    let mut preloads: Vec<String> = Vec::new();
    if !resource_names.is_empty() {
        let _ = writeln!(
            extra_imports,
            "import {{ ClassLoader }} from './std/java/lang/ClassLoader';"
        );
        let list = resource_names
            .iter()
            .map(|n| quote_ts_string(n))
            .collect::<Vec<_>>()
            .join(", ");
        preloads.push(format!("ClassLoader.loadResources([{list}])"));
    }
    if uses_bzip2_wasm {
        let _ = writeln!(
            extra_imports,
            "import {{ Bzip2Wasm }} from './std/natives/bzip2';"
        );
        preloads.push("Bzip2Wasm.load('/wasm/js5-bzip.wasm')".to_string());
    }
    if uses_inflate_wasm {
        let _ = writeln!(
            extra_imports,
            "import {{ InflateWasm }} from './std/natives/inflate';"
        );
        preloads.push("InflateWasm.load('/wasm/js5-inflate.wasm')".to_string());
    }
    if uses_whirlpool_wasm {
        let _ = writeln!(
            extra_imports,
            "import {{ WhirlpoolWasm }} from './std/natives/whirlpool';"
        );
        preloads.push("WhirlpoolWasm.load('/wasm/js5-whirlpool.wasm')".to_string());
    }
    if uses_image_wasm {
        let _ = writeln!(
            extra_imports,
            "import {{ ImageWasm }} from './std/natives/image';"
        );
        preloads.push("ImageWasm.load('/wasm/image-decode.wasm')".to_string());
    }
    // Native libraries are instantiated before boot so the client's synchronous System.load
    // can link them.
    for lib in jni_libraries {
        let _ = writeln!(
            extra_imports,
            "import {{ {} }} from './std/{}';",
            lib.ts_export, lib.ts_module
        );
        preloads.push(format!("{}.load('/wasm/{}.wasm')", lib.ts_export, lib.name));
    }
    for lib in script_libraries {
        let _ = writeln!(
            extra_imports,
            "import {{ {} }} from './std/{}';",
            lib.ts_export, lib.ts_module
        );
        preloads.push(format!("{}.load()", lib.ts_export));
    }
    if !preloads.is_empty() {
        if preloads.len() == 1 {
            let _ = write!(extra_cfg, ",\n    preload: () => {}", preloads[0]);
        } else {
            let _ = write!(
                extra_cfg,
                ",\n    preload: () => Promise.all([{}])",
                preloads.join(", ")
            );
        }
    }

    if uses_jogl {
        let _ = writeln!(
            extra_imports,
            "import {{ initJoglWebGpu }} from './std/gpu';"
        );
    }

    if let Some(ps) = provide_signlink {
        internal_imports.insert(ps.shell_ts_name.clone());
        internal_imports.insert(ps.signlink_ts_name.clone());
        let async_kw = if ps.is_async || uses_jogl {
            "async "
        } else {
            ""
        };
        let jogl_stmt = if uses_jogl {
            "await initJoglWebGpu(); "
        } else {
            ""
        };
        let _ = write!(
            extra_cfg,
            ",\n    beforeInit: {async_kw}() => {{ {jogl_stmt}{}.{}({}); }}",
            ps.shell_ts_name, ps.provide_method_name, ps.ctor_expr
        );
    } else if uses_jogl {
        extra_cfg.push_str(",\n    beforeInit: async () => { await initJoglWebGpu(); }");
    } else if let Some((shell_ts, method_ts)) = loader_applet_provider
        && !signlink_audio.is_some_and(|sa| sa.startpriv_method.is_some())
    {
        // In a browser the client is its own loader: Jagex's signed loader applet hands itself
        // over with provideLoaderApplet before init, which is what makes the client "signed"
        // (disk cache, native libraries, full screen) and gives it a page to report errors to.
        internal_imports.insert(shell_ts.to_string());
        let _ = write!(
            extra_cfg,
            ",\n    beforeInit: () => {{ {shell_ts}.{method_ts}(applet); }}"
        );
    }

    if let Some(sa) = signlink_audio {
        internal_imports.insert(sa.ts_name.clone());
        if provide_signlink.is_none()
            && !uses_jogl
            && let Some(startpriv) = &sa.startpriv_method
        {
            let _ = writeln!(
                extra_imports,
                "import {{ InetAddress }} from './std/java/net/InetAddress';"
            );
            let _ = write!(
                extra_cfg,
                ",\n    beforeInit: (host) => {}.{} (InetAddress.getByName(host))",
                sa.ts_name, startpriv
            );
        }
        if let (Some(midi), Some(midivol), Some(midifade), Some(wave), Some(wavevol)) = (
            &sa.midi_field,
            &sa.midivol_field,
            &sa.midifade_field,
            &sa.wave_field,
            &sa.wavevol_field,
        ) {
            let _ = writeln!(
                extra_imports,
                "import {{ SignlinkAudioBridge }} from './std/web/audio';"
            );
            let _ = write!(
                extra_cfg,
                r#",
    onBoot: () => {{
        new SignlinkAudioBridge(
            {{
                getMidi: () => {cls}.{midi},
                clearMidi: () => {{ {cls}.{midi} = null; }},
                getMidiVol: () => {cls}.{midivol},
                getMidiFade: () => {cls}.{midifade},
                getWave: () => {cls}.{wave},
                clearWave: () => {{ {cls}.{wave} = null; }},
                getWaveVol: () => {cls}.{wavevol},
            }},
            ['/{storage_ns}/SCC1_Florestan.sf2', '/SCC1_Florestan.sf2', '/wasm/SCC1_Florestan.sf2'],
        ).start();
    }}"#,
                cls = sa.ts_name,
            );
        }
    }

    if let Some(tunes) = applet_tunes {
        // the methods are the game's own, on the instance the page would have called
        let game = if delegate.is_some() { "game" } else { "applet" };
        let _ = writeln!(
            extra_imports,
            "import {{ AppletTuneBridge }} from './std/web/audio';"
        );
        let _ = write!(
            extra_cfg,
            r#",
    onBoot: () => {{
        new AppletTuneBridge(
            {{
                getTune: () => {game}.{tune},
                getJingle: () => {game}.{jingle},
                getJingleLength: () => {game}.{jingle_length},
                getCodeBase: () => {game}.getCodeBase()?.href ?? null,
            }},
            ['/{storage_ns}/SCC1_Florestan.sf2', '/SCC1_Florestan.sf2', '/wasm/SCC1_Florestan.sf2'],
        ).start();
    }}"#,
            tune = format!("{}()", tunes.tune),
            jingle = format!("{}()", tunes.jingle),
            jingle_length = format!("{}()", tunes.jingle_length),
        );
    }

    // The generated tables of what reflection and native code know of the client's classes,
    // loaded before anything runs.
    let reflection_import: String = tables
        .iter()
        .map(|t| format!("import './{t}';\n"))
        .collect();

    let internal_import_list: Vec<&str> = internal_imports.iter().map(String::as_str).collect();
    let (instance, init_cb) = if let Some([supply, init, start, stop, destroy]) = delegate {
        extra_imports.push_str("import { Applet } from './std/java/applet/Applet';\n");
        let instance = format!(
            r#"const game = new {applet_ts_name}();
const applet = new class extends Applet {{
    // java.applet.Applet.init()V
    override init() {{ return game.{init}(); }}

    // java.applet.Applet.start()V
    override start() {{ return game.{start}(); }}

    // java.applet.Applet.stop()V
    override stop() {{ return game.{stop}(); }}

    // java.applet.Applet.destroy()V
    override destroy() {{ return game.{destroy}(); }}
}}();"#
        );
        let cb = if init_is_native {
            format!("(app) => game.{supply}(app)")
        } else {
            format!(
                "async (app) => {{ await game.{init_method_name}(); await game.{supply}(app); }}"
            )
        };
        (instance, cb)
    } else {
        let cb = if init_is_native {
            "() => {}".to_string()
        } else {
            format!("(app) => app.{init_method_name}()")
        };
        (format!("const applet = new {applet_ts_name}();"), cb)
    };
    let boot_ts = format!(
        r#"import {{ bootApplet }} from './std/web/host';
{extra_imports}import {{ {internal_syms} }} from '.';
{reflection_import}
{instance}
void bootApplet(applet, {init_cb}, {{
    storageNamespace: '{storage_ns}'{extra_cfg},
}}).catch((err) => {{
    console.error('[lazarus] Failed to boot client:', err);
}});
"#,
        internal_syms = internal_import_list.join(", "),
    );
    std::fs::write(src_dir.join("boot.ts"), boot_ts)?;

    if wasm {
        let entry = r#"import { startWebKitClientWorker } from './std/web/page-host';

if (!startWebKitClientWorker(import.meta.url)) {
    void import('./wasm-boot');
}
"#;
        std::fs::write(src_dir.join("wasm-entry.ts"), entry)?;
    } else {
        let _ = std::fs::remove_file(src_dir.join("wasm-entry.ts"));
    }
    // Both builds load a single client.js from the page, including hosts that embed the HTML.
    let _ = std::fs::remove_file(src_dir.join("page.ts"));

    let title = format!("{page_title} (rs-lazarus)");
    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
    <meta charset="utf-8" />
    <meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>{title}</title>
    <style>
        html, body {{
            margin: 0;
            padding: 0;
            width: 100%;
            height: 100%;
            height: 100dvh;
            background: #000;
            display: flex;
            align-items: center;
            justify-content: center;
            overflow: hidden;
            overscroll-behavior: none;
        }}
        canvas {{
            width: auto;
            height: auto;
            max-width: 100vw;
            max-height: 100dvh;
            object-fit: contain;
            display: block;
            outline: none;
            touch-action: pinch-zoom;
            -webkit-user-select: none;
            user-select: none;
            -webkit-touch-callout: none;
        }}
    </style>
</head>
<body>
    <canvas id="canvas" width="765" height="503" data-page-cursor></canvas>
    <script type="module" src="./dist/client.js"></script>
</body>
</html>
"#
    );
    std::fs::write(out_dir.join("client.html"), html)?;
    // the page's name before it was client.html
    let _ = std::fs::remove_file(out_dir.join("index.html"));
    Ok(())
}

/// Writes the client's `package.json` and `tsconfig.json`. Its dev dependencies are `std`'s
/// (`dev_deps`, from `std/package.json`): what formatting, type-checking and bundling it take,
/// leaving out `@webgpu/types` for a client without the GPU driver. Its `build` script makes the
/// same `dist/` the decompiler did: the WasmGC client (`wasm`), or the TypeScript as it is. The other
/// of the two, where the project can build it, is `build:ts` or `build:wasm`.
fn write_project_configs(out_dir: &Path, dev_deps: &[(String, String)], wasm: bool) -> Result<()> {
    const BUNDLE: &str = "bun tools/bundle.ts .";
    const BUILD_WASM: &str = "bun tools/wasm/build.ts .";
    let builds: &[(&str, &str)] = if wasm {
        &[("build", BUILD_WASM), ("build:ts", BUNDLE)]
    } else if out_dir.join("tools/wasm/build.ts").is_file() {
        &[("build", BUNDLE), ("build:wasm", BUILD_WASM)]
    } else {
        &[("build", BUNDLE)]
    };
    let builds: Vec<String> = builds
        .iter()
        .map(|(name, command)| format!("    \"{name}\": \"{command}\""))
        .collect();
    let gpu = out_dir.join("src").join("std").join("gpu").is_dir();
    let deps: Vec<String> = dev_deps
        .iter()
        .filter(|(name, _)| gpu || name != "@webgpu/types")
        .map(|(name, version)| {
            format!(
                "    {}: {}",
                serde_json::Value::from(name.as_str()),
                serde_json::Value::from(version.as_str())
            )
        })
        .collect();
    let pkg = format!(
        r#"{{
  "name": "lazarus-decompiled-client",
  "private": true,
  "type": "module",
  "imports": {{ "{CLIENT_PACKAGE_IMPORT}": "./src/index.ts" }},
  "scripts": {{
    "typecheck": "tsc --noEmit",
{builds}
  }},
  "devDependencies": {{
{}
  }}
}}
"#,
        deps.join(",\n"),
        builds = builds.join(",\n"),
    );
    std::fs::write(out_dir.join("package.json"), pkg)?;

    let tsconfig = r#"{
  "include": ["src/**/*"],
  "compilerOptions": {
    "lib": ["ESNext", "DOM"],
    "target": "ESNext",
    "module": "ESNext",
    "moduleDetection": "force",
    "moduleResolution": "bundler",
    "verbatimModuleSyntax": true,
    "noEmit": true,
    "strict": true,
    "skipLibCheck": true,
    "noFallthroughCasesInSwitch": true,
    "noImplicitOverride": true,
    "noImplicitAny": true
  }
}
"#;
    std::fs::write(out_dir.join("tsconfig.json"), tsconfig)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParamRuntimeTag {
    Boolean,
    Number,
    BigInt,
    RefOrArray,
}

impl ParamRuntimeTag {
    fn from_field_type(ft: &FieldType) -> Self {
        match ft {
            FieldType::Base(BaseType::Boolean) => Self::Boolean,
            FieldType::Base(BaseType::Long) => Self::BigInt,
            FieldType::Base(_) => Self::Number,
            FieldType::Object(_) | FieldType::Array(_) => Self::RefOrArray,
        }
    }

    fn ts_check(self, expr: &str) -> String {
        match self {
            Self::Boolean => format!("typeof {expr} === 'boolean'"),
            Self::Number => format!("typeof {expr} === 'number'"),
            Self::BigInt => format!("typeof {expr} === 'bigint'"),
            Self::RefOrArray => {
                format!("(typeof {expr} === 'object' || typeof {expr} === 'string')")
            }
        }
    }
}

#[derive(Debug, Clone)]
struct NativeCtorEntry {
    ctor_desc: String,
    init_ts_name: String,
    /// Kept `(original_jvm_param_index, field_type)` pairs after unused dummy param elimination.
    params: Vec<(usize, FieldType)>,
}

/// The value a parameter of the class's one constructor takes when a caller leaves it out: what
/// a constructor folded into it (`fold_ctors`) passed in its place.
#[derive(Debug, Clone, PartialEq)]
enum CtorDefault {
    Const(IrExpr),
    /// the constructor's parameter at this kept position
    Param(usize),
    /// no caller passes it and the body never reads it: left out
    Unused,
}

#[derive(Debug, Clone)]
enum ClassCtorPlan {
    DefaultEmpty,
    SingleNative {
        ctor_desc: String,
        /// callable without arguments (no parameters, or defaults for all of them)
        is_zero_arg: bool,
        /// the other constructors, folded into this one (callers pass fewer arguments)
        folded: Vec<String>,
        /// per kept parameter, its default (empty when nothing was folded)
        defaults: Vec<Option<CtorDefault>>,
        /// its one parameter is optional: without it the constructor does nothing more (an
        /// empty constructor was folded in), so its body runs only when it is passed
        optional: bool,
    },
    OverloadedNative {
        native_ctors: Vec<NativeCtorEntry>,
        allow_zero_arg: bool,
    },
    FactoryOnly,
}

impl ClassCtorPlan {
    fn supports_native_ctor(&self, desc: &str) -> bool {
        match self {
            Self::DefaultEmpty => desc == "()V",
            Self::SingleNative {
                ctor_desc, folded, ..
            } => ctor_desc == desc || folded.iter().any(|d| d == desc),
            Self::OverloadedNative { native_ctors, .. } => {
                native_ctors.iter().any(|e| e.ctor_desc == desc)
            }
            Self::FactoryOnly => false,
        }
    }

    fn is_single_native_for(&self, desc: &str) -> bool {
        matches!(self, Self::SingleNative { ctor_desc, .. } if ctor_desc == desc)
    }

    fn allows_zero_arg_super(&self) -> bool {
        match self {
            Self::DefaultEmpty | Self::FactoryOnly => true,
            Self::SingleNative { is_zero_arg, .. } => *is_zero_arg,
            Self::OverloadedNative {
                native_ctors,
                allow_zero_arg,
            } => *allow_zero_arg || native_ctors.iter().any(|e| e.params.is_empty()),
        }
    }
}

fn ctor_factory_name(init_ts_name: &str) -> String {
    if let Some(rest) = init_ts_name.strip_prefix("$init_") {
        return format!("$new_{rest}");
    }
    format!("$new_{}", sanitize_member_ident(init_ts_name))
}

/// Computes the exact fixed-point set of internal `(class, method, descriptor)` tuples that must
/// be `async` using the **post-deobfuscated IR** (so stripped Jagex `catch (RuntimeException)`
/// error-reporting wrappers never falsely infect pure methods with `async`/`Promise`).
/// Override families: the virtual methods one call site may reach. A method joins the family of
/// every ancestor's method of the same signature, and an interface method also joins whatever
/// implements it in each implementing class, even when that is inherited from a superclass that
/// does not itself implement the interface. Methods that merely share a name and descriptor in
/// one connected hierarchy without a common declaration are not reachable from one call site, so
/// they need not agree (on being async, for one), unlike what a walk of the whole hierarchy assumes.
struct OverrideFamilies {
    family_of: BTreeMap<(String, String, String), usize>,
    members: Vec<Vec<(String, String, String)>>,
}

impl OverrideFamilies {
    fn new(
        parents: &BTreeMap<String, Vec<String>>,
        superclass: &BTreeMap<String, String>,
        interfaces: &BTreeSet<String>,
        defined_virtual: &BTreeMap<String, BTreeSet<(String, String)>>,
    ) -> Self {
        type MethodKey = (String, String, String);
        let mut keys: Vec<MethodKey> = Vec::new();
        let mut ids: BTreeMap<MethodKey, usize> = BTreeMap::new();
        for (cls, sigs) in defined_virtual {
            for (n, d) in sigs {
                ids.insert((cls.clone(), n.clone(), d.clone()), keys.len());
                keys.push((cls.clone(), n.clone(), d.clone()));
            }
        }
        let mut uf: Vec<usize> = (0..keys.len()).collect();
        fn find(uf: &mut [usize], x: usize) -> usize {
            let mut r = x;
            while uf[r] != r {
                r = uf[r];
            }
            let mut c = x;
            while uf[c] != r {
                let n = uf[c];
                uf[c] = r;
                c = n;
            }
            r
        }
        let union = |uf: &mut Vec<usize>, a: usize, b: usize| {
            let (ra, rb) = (find(uf, a), find(uf, b));
            if ra != rb {
                uf[ra] = rb;
            }
        };
        let ancestors = |cls: &str| -> BTreeSet<String> {
            let mut set = BTreeSet::new();
            let mut stack: Vec<String> = parents.get(cls).cloned().unwrap_or_default();
            while let Some(p) = stack.pop() {
                if set.insert(p.clone())
                    && let Some(ps) = parents.get(&p)
                {
                    stack.extend(ps.iter().cloned());
                }
            }
            set
        };
        let all_classes: BTreeSet<&String> = defined_virtual.keys().chain(parents.keys()).collect();
        for cls in all_classes {
            let anc = ancestors(cls);
            // A method overrides the same signature declared by any ancestor.
            if let Some(sigs) = defined_virtual.get(cls) {
                for (n, d) in sigs {
                    let i = ids[&(cls.clone(), n.clone(), d.clone())];
                    for a in &anc {
                        if let Some(&j) = ids.get(&(a.clone(), n.clone(), d.clone())) {
                            union(&mut uf, i, j);
                        }
                    }
                }
            }
            // An interface method is implemented by the first declaration up this class's
            // superclass chain, inherited or not.
            for iface in anc.iter().filter(|a| interfaces.contains(*a)) {
                let Some(isigs) = defined_virtual.get(iface) else {
                    continue;
                };
                for (n, d) in isigs {
                    let j = ids[&(iface.clone(), n.clone(), d.clone())];
                    let mut cur = Some(cls.clone());
                    let mut depth = 0;
                    while let Some(c) = cur {
                        depth += 1;
                        if depth > 64 {
                            break;
                        }
                        if let Some(&i) = ids.get(&(c.clone(), n.clone(), d.clone())) {
                            union(&mut uf, i, j);
                            break;
                        }
                        cur = superclass.get(&c).cloned();
                    }
                }
            }
        }
        let mut by_root: BTreeMap<usize, usize> = BTreeMap::new();
        let mut members: Vec<Vec<MethodKey>> = Vec::new();
        let mut family_of = BTreeMap::new();
        for (i, k) in keys.iter().enumerate() {
            let r = find(&mut uf, i);
            let f = *by_root.entry(r).or_insert_with(|| {
                members.push(Vec::new());
                members.len() - 1
            });
            members[f].push(k.clone());
            family_of.insert(k.clone(), f);
        }
        Self { family_of, members }
    }

    /// The methods that must agree with `key` (including `key`), or none for a non-virtual method.
    fn family(&self, key: &(String, String, String)) -> &[(String, String, String)] {
        self.family_of
            .get(key)
            .map_or(&[], |&f| self.members[f].as_slice())
    }
}

/// For each virtual method, the methods a call resolved to it can reach at run time: itself, its
/// overrides in subclasses and, for an interface method, whatever implements it in each
/// implementing class (inherited or not). `callers_of` is the reverse: the declarations whose
/// calls may land on a method.
struct DispatchSets {
    targets: BTreeMap<(String, String, String), Vec<(String, String, String)>>,
    callers_of: BTreeMap<(String, String, String), Vec<(String, String, String)>>,
}

impl DispatchSets {
    fn new(
        families: &OverrideFamilies,
        children: &BTreeMap<String, Vec<String>>,
        superclass: &BTreeMap<String, String>,
        interfaces: &BTreeSet<String>,
        defined_virtual: &BTreeMap<String, BTreeSet<(String, String)>>,
    ) -> Self {
        type MethodKey = (String, String, String);
        let descendants = |cls: &str| -> BTreeSet<String> {
            let mut set = BTreeSet::new();
            let mut stack: Vec<String> = children.get(cls).cloned().unwrap_or_default();
            while let Some(c) = stack.pop() {
                if set.insert(c.clone())
                    && let Some(cs) = children.get(&c)
                {
                    stack.extend(cs.iter().cloned());
                }
            }
            set
        };
        let mut targets: BTreeMap<MethodKey, Vec<MethodKey>> = BTreeMap::new();
        let mut callers_of: BTreeMap<MethodKey, Vec<MethodKey>> = BTreeMap::new();
        for members in &families.members {
            for t in members {
                let below = descendants(&t.0);
                let mut reach: BTreeSet<MethodKey> = members
                    .iter()
                    .filter(|m| m.0 == t.0 || below.contains(&m.0))
                    .cloned()
                    .collect();
                if interfaces.contains(&t.0) {
                    for cls in below.iter().filter(|c| !interfaces.contains(*c)) {
                        let mut cur = Some(cls.clone());
                        let mut depth = 0;
                        while let Some(c) = cur {
                            depth += 1;
                            if depth > 64 {
                                break;
                            }
                            if defined_virtual
                                .get(&c)
                                .is_some_and(|sigs| sigs.contains(&(t.1.clone(), t.2.clone())))
                            {
                                reach.insert((c, t.1.clone(), t.2.clone()));
                                break;
                            }
                            cur = superclass.get(&c).cloned();
                        }
                    }
                }
                for m in &reach {
                    callers_of.entry(m.clone()).or_default().push(t.clone());
                }
                targets.insert(t.clone(), reach.into_iter().collect());
            }
        }
        Self {
            targets,
            callers_of,
        }
    }

    /// What a call resolved to `key` may reach; just `key` for a non-virtual method.
    fn targets_of<'a>(
        &'a self,
        key: &'a (String, String, String),
    ) -> Vec<&'a (String, String, String)> {
        self.targets
            .get(key)
            .map_or_else(|| vec![key], |t| t.iter().collect())
    }

    /// The declarations whose calls may reach `key`; just `key` for a non-virtual method.
    fn declarations_reaching<'a>(
        &'a self,
        key: &'a (String, String, String),
    ) -> Vec<&'a (String, String, String)> {
        self.callers_of
            .get(key)
            .map_or_else(|| vec![key], |t| t.iter().collect())
    }
}

/// The methods that must be `async`: those whose own body can suspend (a blocking JDK call, or a
/// call that may reach an async method), plus overrides of an async method, which TypeScript
/// requires to return a Promise as well. A method that merely shares a family with an async
/// one stays synchronous; calls into such a family await only when they get a Promise back.
/// The methods that must be `async`: `seeds` and everything that can call or override one, except
/// the `sync` methods (which also stop it spreading through them to their callers).
fn async_closure(
    seeds: &BTreeSet<(String, String, String)>,
    reverse_calls: &BTreeMap<(String, String, String), BTreeSet<(String, String, String)>>,
    dispatch: &DispatchSets,
    concrete: &BTreeSet<(String, String, String)>,
    sync: &BTreeSet<(String, String, String)>,
    want_reasons: bool,
) -> (
    BTreeSet<(String, String, String)>,
    BTreeMap<(String, String, String), String>,
) {
    type MethodKey = (String, String, String);
    let mut set: BTreeSet<MethodKey> = BTreeSet::new();
    let mut reason: BTreeMap<MethodKey, String> = BTreeMap::new();
    let mut work: Vec<MethodKey> = seeds.iter().cloned().collect();
    if want_reasons {
        for s in seeds {
            reason.insert(s.clone(), "seed".to_string());
        }
    }
    while let Some(k) = work.pop() {
        if sync.contains(&k) || !set.insert(k.clone()) {
            continue;
        }
        for decl in dispatch.declarations_reaching(&k) {
            if let Some(callers) = reverse_calls.get(decl) {
                for c in callers {
                    if !set.contains(c) {
                        if want_reasons {
                            reason
                                .entry(c.clone())
                                .or_insert_with(|| format!("calls {}.{}{}", k.0, k.1, k.2));
                        }
                        work.push(c.clone());
                    }
                }
            }
        }
        for m in dispatch.targets_of(&k) {
            if *m != k && (concrete.contains(m) || concrete.contains(&k)) && !set.contains(m) {
                if want_reasons {
                    reason
                        .entry(m.clone())
                        .or_insert_with(|| format!("overrides {}.{}{}", k.0, k.1, k.2));
                }
                work.push(m.clone());
            }
        }
    }
    (set, reason)
}

/// How a call reaches its targets when only some of them are async.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CallAwait {
    /// Every implementation it can reach is async: `await` the call.
    Always,
    /// Some are: await only when the call returns a Promise.
    IfPromise,
}

/// Calling conventions for virtual families with mixed implementations and mapped methods
/// whose bytecode can complete before reaching a blocking call.
pub(crate) struct MaybeAsync {
    pub(crate) calls: BTreeMap<(String, String, String), CallAwait>,
    pub(crate) returns: BTreeSet<(String, String, String)>,
    /// Methods kept synchronous by `sync` rows: inside them nothing is awaited.
    pub(crate) sync: BTreeSet<(String, String, String)>,
    /// Methods that can finish synchronously or suspend partway through their body.
    conditional_bodies: BTreeSet<MethodKey>,
}

impl MaybeAsync {
    fn new(
        dispatch: &DispatchSets,
        concrete: &BTreeSet<(String, String, String)>,
        async_set: &BTreeSet<(String, String, String)>,
    ) -> Self {
        let mut calls = BTreeMap::new();
        let mut returns = BTreeSet::new();
        for (decl, targets) in &dispatch.targets {
            let impls: Vec<_> = targets.iter().filter(|t| concrete.contains(*t)).collect();
            let n_async = impls.iter().filter(|t| async_set.contains(**t)).count();
            if n_async == 0 {
                continue;
            }
            calls.insert(
                decl.clone(),
                if n_async == impls.len() {
                    CallAwait::Always
                } else {
                    CallAwait::IfPromise
                },
            );
            if !async_set.contains(decl) {
                returns.insert(decl.clone());
            }
        }
        Self {
            calls,
            returns,
            sync: BTreeSet::new(),
            conditional_bodies: BTreeSet::new(),
        }
    }

    /// An instance method can change its return type independently only if neither a superclass
    /// nor an interface nor an overriding implementation shares its dispatch contract.
    fn mark_conditional_bodies(
        &mut self,
        mappings: &MappingSet,
        resolver: &NameResolver,
        dispatch: &DispatchSets,
        blocking: &BTreeSet<MethodKey>,
    ) {
        for (owner, class) in &mappings.classes {
            for (name, desc) in class.maybe_async.keys() {
                let key = (owner.clone(), name.clone(), desc.clone());
                let independent = resolver.methods.get(&key).is_some_and(|m| {
                    m.is_static
                        || (!m.is_override
                            && !m.is_jdk_override
                            && dispatch.targets_of(&key).len() == 1
                            && dispatch.declarations_reaching(&key).len() == 1)
                });
                if !independent || name.starts_with('<') {
                    eprintln!(
                        "warning: maybe_async row {owner}.{name}{desc}: expected a static or independent instance method"
                    );
                } else if blocking.contains(&key) {
                    self.conditional_bodies.insert(key);
                }
            }
        }
    }
}

/// The calls (`owner`, `name`, `descriptor`) whose result a method uses: every call except one that
/// is a statement of its own, and every constructor call (the object is used afterwards).
fn calls_whose_result_is_used(ir: &IrMethod) -> Vec<(String, String, String)> {
    calls_in(ir, false)
}

/// The calls a method makes; with `all` false, only those whose result it uses.
fn calls_in(ir: &IrMethod, all: bool) -> Vec<(String, String, String)> {
    fn expr(e: &IrExpr, used: bool, out: &mut Vec<(String, String, String)>) {
        match e {
            IrExpr::Invoke {
                method,
                receiver,
                args,
                ..
            } => {
                if used || method.name == "<init>" {
                    out.push((
                        method.owner.clone(),
                        method.name.clone(),
                        method.descriptor.clone(),
                    ));
                }
                if let Some(r) = receiver {
                    expr(r, true, out);
                }
                for a in args {
                    expr(a, true, out);
                }
            }
            IrExpr::NewObject {
                class,
                ctor_desc,
                args,
            }
            | IrExpr::NewExternal {
                class,
                ctor_desc,
                args,
            } => {
                out.push((class.clone(), "<init>".to_string(), ctor_desc.clone()));
                for a in args {
                    expr(a, true, out);
                }
            }
            IrExpr::BinOp { lhs, rhs, .. }
            | IrExpr::ArrayLoad {
                array: lhs,
                index: rhs,
                ..
            } => {
                expr(lhs, true, out);
                expr(rhs, true, out);
            }
            IrExpr::UnOp { operand: x, .. }
            | IrExpr::ArrayLength(x)
            | IrExpr::GetField { receiver: x, .. }
            | IrExpr::NewArray { length: x, .. }
            | IrExpr::CheckCast { expr: x, .. }
            | IrExpr::InstanceOf { expr: x, .. }
            | IrExpr::PostIncField { receiver: x, .. } => expr(x, true, out),
            IrExpr::ArrayInit { elements: xs, .. }
            | IrExpr::MultiANewArray { dims: xs, .. }
            | IrExpr::StringConcat(xs) => {
                for x in xs {
                    expr(x, true, out);
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                condition(cond, out);
                expr(then_expr, true, out);
                expr(else_expr, true, out);
            }
            _ => {}
        }
    }
    fn condition(c: &IrCondition, out: &mut Vec<(String, String, String)>) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                expr(lhs, true, out);
                expr(rhs, true, out);
            }
            IrCondition::IsNull { expr: e, .. } => expr(e, true, out),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                condition(a, out);
                condition(b, out);
            }
        }
    }
    let mut out = Vec::new();
    for b in &ir.blocks {
        for s in &b.stmts {
            match s {
                IrStmt::Expr(e) => expr(e, all, &mut out),
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::PutStatic { value, .. } => expr(value, true, &mut out),
                IrStmt::ArrayStore {
                    array,
                    index,
                    value,
                    ..
                } => {
                    expr(array, true, &mut out);
                    expr(index, true, &mut out);
                    expr(value, true, &mut out);
                }
                IrStmt::PutField {
                    receiver, value, ..
                } => {
                    expr(receiver, true, &mut out);
                    expr(value, true, &mut out);
                }
                IrStmt::MonitorEnter(e) | IrStmt::MonitorExit(e) => expr(e, true, &mut out),
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => condition(cond, &mut out),
            IrTerminator::Switch { expr: e, .. }
            | IrTerminator::Return(Some(e))
            | IrTerminator::Throw(e) => expr(e, true, &mut out),
            _ => {}
        }
    }
    out
}

/// Methods named by `sync` rows, by obfuscated `(class, name, descriptor)`.
fn sync_methods(mappings: &MappingSet) -> BTreeSet<(String, String, String)> {
    mappings
        .classes
        .iter()
        .flat_map(|(class, cm)| {
            cm.sync
                .keys()
                .map(move |(name, desc)| (class.clone(), name.clone(), desc.clone()))
        })
        .collect()
}

/// Returns the async methods, the async methods that hold monitors, how virtual calls await, and
/// which mapped `sync` methods are emitted synchronously (excluding those that use the
/// result of an `async` or blocking call and so must stay `async`).
fn compute_async_methods_from_ir(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    mappings: &MappingSet,
    resolver: &NameResolver,
) -> (
    BTreeSet<(String, String, String)>,
    BTreeSet<(String, String, String)>,
    MaybeAsync,
    BTreeSet<(String, String, String)>,
) {
    type MethodKey = (String, String, String);

    let internal_classes: BTreeSet<&str> = classes.iter().map(|c| c.this_class.as_str()).collect();
    let mut reverse_calls: BTreeMap<MethodKey, BTreeSet<MethodKey>> = BTreeMap::new();
    let mut async_seeds: BTreeSet<MethodKey> = BTreeSet::new();
    let mut monitor_seeds: BTreeSet<MethodKey> = BTreeSet::new();

    let mut parents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut defined_virtual: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();
    let mut superclass: BTreeMap<String, String> = BTreeMap::new();
    let mut interface_classes: BTreeSet<String> = BTreeSet::new();

    for cf in classes {
        if cf.access_flags.is_interface() {
            interface_classes.insert(cf.this_class.clone());
        }
        if let Some(sup) = &cf.super_class
            && internal_classes.contains(sup.as_str())
        {
            superclass.insert(cf.this_class.clone(), sup.clone());
            parents
                .entry(cf.this_class.clone())
                .or_default()
                .push(sup.clone());
            children
                .entry(sup.clone())
                .or_default()
                .push(cf.this_class.clone());
        }
        for iface in &cf.interfaces {
            if internal_classes.contains(iface.as_str()) {
                parents
                    .entry(cf.this_class.clone())
                    .or_default()
                    .push(iface.clone());
                children
                    .entry(iface.clone())
                    .or_default()
                    .push(cf.this_class.clone());
            }
        }
        let vset = defined_virtual.entry(cf.this_class.clone()).or_default();
        for m in &cf.methods {
            if !m.access_flags.is_static()
                && !m.access_flags.is_private()
                && m.name != "<init>"
                && m.name != "<clinit>"
            {
                vset.insert((m.name.clone(), m.descriptor.clone()));
            }
        }
    }

    // Bytecode may name a subclass for inherited static methods as well as virtual ones.
    let mut declarations = defined_virtual.clone();
    let mut call_parents = parents.clone();
    for cf in classes {
        let signatures = declarations.entry(cf.this_class.clone()).or_default();
        signatures.extend(
            cf.methods
                .iter()
                .map(|m| (m.name.clone(), m.descriptor.clone())),
        );
        if let Some(sup) = &cf.super_class
            && !internal_classes.contains(sup.as_str())
        {
            call_parents
                .entry(cf.this_class.clone())
                .or_default()
                .insert(0, sup.clone());
        }
    }

    fn uses_current_fiber(owner: &str, name: &str) -> bool {
        matches!(
            (owner, name),
            ("java/lang/ThreadLocal", "get" | "set" | "remove")
                | (
                    "java/util/concurrent/locks/ReentrantLock",
                    "lock" | "tryLock" | "unlock"
                )
                | ("java/lang/Thread", "currentThread" | "interrupted")
        )
    }

    fn record_call(
        owner: &str,
        name: &str,
        desc: &str,
        caller: &MethodKey,
        internal_classes: &BTreeSet<&str>,
        parents: &BTreeMap<String, Vec<String>>,
        defined_virtual: &BTreeMap<String, BTreeSet<(String, String)>>,
        async_seeds: &mut BTreeSet<MethodKey>,
        reverse_calls: &mut BTreeMap<MethodKey, BTreeSet<MethodKey>>,
    ) {
        if !internal_classes.contains(owner) {
            if uses_current_fiber(owner, name) {
                reverse_calls
                    .entry((owner.to_owned(), name.to_owned(), desc.to_owned()))
                    .or_default()
                    .insert(caller.clone());
            }
            if is_blocking_jdk_call(owner, name, desc) {
                async_seeds.insert(caller.clone());
            }
        } else if !is_fire_and_forget_method(owner, name, desc) {
            let mut target_owner = owner.to_string();
            let sig = (name.to_string(), desc.to_string());
            if let Some(mset) = defined_virtual.get(owner)
                && !mset.contains(&sig)
            {
                let mut cur = owner.to_string();
                let mut depth = 0usize;
                while let Some(ps) = parents.get(&cur) {
                    depth += 1;
                    if depth > 64 {
                        break;
                    }
                    let Some(next) = ps.first() else { break };
                    cur = next.clone();
                    if !internal_classes.contains(cur.as_str())
                        && is_blocking_jdk_call(&cur, name, desc)
                    {
                        async_seeds.insert(caller.clone());
                        return;
                    }
                    if defined_virtual.get(&cur).is_some_and(|s| s.contains(&sig)) {
                        target_owner = cur;
                        break;
                    }
                }
            }
            reverse_calls
                .entry((target_owner, name.to_string(), desc.to_string()))
                .or_default()
                .insert(caller.clone());
        }
    }

    fn visit_expr(
        e: &IrExpr,
        caller: &MethodKey,
        internal_classes: &BTreeSet<&str>,
        parents: &BTreeMap<String, Vec<String>>,
        defined_virtual: &BTreeMap<String, BTreeSet<(String, String)>>,
        async_seeds: &mut BTreeSet<MethodKey>,
        reverse_calls: &mut BTreeMap<MethodKey, BTreeSet<MethodKey>>,
    ) {
        match e {
            IrExpr::Invoke {
                method,
                receiver,
                args,
                ..
            } => {
                if let Some(r) = receiver {
                    visit_expr(
                        r,
                        caller,
                        internal_classes,
                        parents,
                        defined_virtual,
                        async_seeds,
                        reverse_calls,
                    );
                }
                for a in args {
                    visit_expr(
                        a,
                        caller,
                        internal_classes,
                        parents,
                        defined_virtual,
                        async_seeds,
                        reverse_calls,
                    );
                }
                record_call(
                    &method.owner,
                    &method.name,
                    &method.descriptor,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            IrExpr::NewObject {
                class,
                ctor_desc,
                args,
            } => {
                for a in args {
                    visit_expr(
                        a,
                        caller,
                        internal_classes,
                        parents,
                        defined_virtual,
                        async_seeds,
                        reverse_calls,
                    );
                }
                record_call(
                    class,
                    "<init>",
                    ctor_desc,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            IrExpr::NewExternal {
                class,
                ctor_desc,
                args,
            } => {
                for a in args {
                    visit_expr(
                        a,
                        caller,
                        internal_classes,
                        parents,
                        defined_virtual,
                        async_seeds,
                        reverse_calls,
                    );
                }
                record_call(
                    class,
                    "<init>",
                    ctor_desc,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                visit_expr(
                    lhs,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
                visit_expr(
                    rhs,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::GetField {
                receiver: operand, ..
            }
            | IrExpr::PostIncField {
                receiver: operand, ..
            }
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. } => {
                visit_expr(
                    operand,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            IrExpr::ArrayLoad { array, index, .. } => {
                visit_expr(
                    array,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
                visit_expr(
                    index,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::StringConcat(args) => {
                for a in args {
                    visit_expr(
                        a,
                        caller,
                        internal_classes,
                        parents,
                        defined_virtual,
                        async_seeds,
                        reverse_calls,
                    );
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                visit_cond(
                    cond,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
                visit_expr(
                    then_expr,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
                visit_expr(
                    else_expr,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            _ => {}
        }
    }

    fn visit_cond(
        c: &IrCondition,
        caller: &MethodKey,
        internal_classes: &BTreeSet<&str>,
        parents: &BTreeMap<String, Vec<String>>,
        defined_virtual: &BTreeMap<String, BTreeSet<(String, String)>>,
        async_seeds: &mut BTreeSet<MethodKey>,
        reverse_calls: &mut BTreeMap<MethodKey, BTreeSet<MethodKey>>,
    ) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                visit_expr(
                    lhs,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
                visit_expr(
                    rhs,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            IrCondition::IsNull { expr, .. } => {
                visit_expr(
                    expr,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                visit_cond(
                    a,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
                visit_cond(
                    b,
                    caller,
                    internal_classes,
                    parents,
                    defined_virtual,
                    async_seeds,
                    reverse_calls,
                );
            }
        }
    }

    for class_irs in lifted_by_class {
        for ir in class_irs {
            let caller: MethodKey = (
                ir.class_name.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            for b in &ir.blocks {
                for s in &b.stmts {
                    match s {
                        IrStmt::MonitorEnter(value) | IrStmt::MonitorExit(value) => {
                            monitor_seeds.insert(caller.clone());
                            visit_expr(
                                value,
                                &caller,
                                &internal_classes,
                                &call_parents,
                                &declarations,
                                &mut async_seeds,
                                &mut reverse_calls,
                            );
                        }
                        IrStmt::AssignLocal { value, .. }
                        | IrStmt::AssignTemp { value, .. }
                        | IrStmt::AssignStackReg { value, .. }
                        | IrStmt::PutStatic { value, .. }
                        | IrStmt::Expr(value) => visit_expr(
                            value,
                            &caller,
                            &internal_classes,
                            &call_parents,
                            &declarations,
                            &mut async_seeds,
                            &mut reverse_calls,
                        ),
                        IrStmt::ArrayStore {
                            array,
                            index,
                            value,
                            ..
                        } => {
                            visit_expr(
                                array,
                                &caller,
                                &internal_classes,
                                &call_parents,
                                &declarations,
                                &mut async_seeds,
                                &mut reverse_calls,
                            );
                            visit_expr(
                                index,
                                &caller,
                                &internal_classes,
                                &call_parents,
                                &declarations,
                                &mut async_seeds,
                                &mut reverse_calls,
                            );
                            visit_expr(
                                value,
                                &caller,
                                &internal_classes,
                                &call_parents,
                                &declarations,
                                &mut async_seeds,
                                &mut reverse_calls,
                            );
                        }
                        IrStmt::PutField {
                            receiver, value, ..
                        } => {
                            visit_expr(
                                receiver,
                                &caller,
                                &internal_classes,
                                &call_parents,
                                &declarations,
                                &mut async_seeds,
                                &mut reverse_calls,
                            );
                            visit_expr(
                                value,
                                &caller,
                                &internal_classes,
                                &call_parents,
                                &declarations,
                                &mut async_seeds,
                                &mut reverse_calls,
                            );
                        }
                    }
                }
                match &b.terminator {
                    IrTerminator::CondBranch { cond, .. } => visit_cond(
                        cond,
                        &caller,
                        &internal_classes,
                        &call_parents,
                        &declarations,
                        &mut async_seeds,
                        &mut reverse_calls,
                    ),
                    IrTerminator::Switch { expr, .. }
                    | IrTerminator::Return(Some(expr))
                    | IrTerminator::Throw(expr) => visit_expr(
                        expr,
                        &caller,
                        &internal_classes,
                        &call_parents,
                        &declarations,
                        &mut async_seeds,
                        &mut reverse_calls,
                    ),
                    _ => {}
                }
            }
        }
    }

    let families =
        OverrideFamilies::new(&parents, &superclass, &interface_classes, &defined_virtual);
    let dispatch = DispatchSets::new(
        &families,
        &children,
        &superclass,
        &interface_classes,
        &defined_virtual,
    );
    let concrete: BTreeSet<MethodKey> = classes
        .iter()
        .flat_map(|cf| {
            cf.methods
                .iter()
                .filter(|m| !m.access_flags.is_abstract())
                .map(|m| (cf.this_class.clone(), m.name.clone(), m.descriptor.clone()))
        })
        .collect();
    let report_path = std::env::var_os("LAZARUS_ASYNC_REPORT");
    let report_seeds = report_path.as_ref().map(|_| async_seeds.clone());

    // A `sync` method is never async, so nothing it calls makes it or its callers async. One that
    // uses the result of an async call or a blocking JDK call cannot be synchronous: it is dropped
    // from the set, with a warning, and the closure is computed again.
    let irs_by_key: BTreeMap<MethodKey, &IrMethod> = lifted_by_class
        .iter()
        .flatten()
        .map(|ir| {
            (
                (
                    ir.class_name.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                ),
                ir,
            )
        })
        .collect();
    let declaring = |(owner, name, desc): &MethodKey| -> MethodKey {
        let sig = (name.clone(), desc.clone());
        let mut cur = owner.clone();
        for _ in 0..64 {
            if declarations.get(&cur).is_none_or(|s| s.contains(&sig)) {
                break;
            }
            match parents.get(&cur).and_then(|ps| ps.first()) {
                Some(p) => cur = p.clone(),
                None => return (owner.clone(), name.clone(), desc.clone()),
            }
        }
        (cur, name.clone(), desc.clone())
    };
    let explicit_sync: BTreeSet<MethodKey> = sync_methods(mappings)
        .iter()
        .filter(|k| {
            let known = irs_by_key.contains_key(*k);
            if !known {
                eprintln!("warning: sync row {}.{}{}: no such method", k.0, k.1, k.2);
            }
            known
        })
        .cloned()
        .collect();
    // Static initializers run inside synchronous `static { deferClassInitialization(...); }`
    // blocks and can never `await`. Treating `<clinit>` (and any internal helper whose return
    // value a `<clinit>` transitively uses) as `sync` detaches dead-branch void async calls
    // (e.g. opaque-predicate traps in 669–699 clients) instead of emitting illegal `await`.
    let mut sync = explicit_sync.clone();
    let mut clinit_work: Vec<MethodKey> = irs_by_key
        .keys()
        .filter(|k| k.1 == "<clinit>")
        .cloned()
        .collect();
    for k in &clinit_work {
        sync.insert(k.clone());
    }
    while let Some(k) = clinit_work.pop() {
        let Some(ir) = irs_by_key.get(&k) else {
            continue;
        };
        for call in calls_whose_result_is_used(ir) {
            if !internal_classes.contains(call.0.as_str()) {
                continue;
            }
            let decl = declaring(&call);
            if irs_by_key.contains_key(&decl) && sync.insert(decl.clone()) {
                clinit_work.push(decl.clone());
            }
            if let Some(impls) = dispatch.targets.get(&decl) {
                for imp in impls {
                    if irs_by_key.contains_key(imp) && sync.insert(imp.clone()) {
                        clinit_work.push(imp.clone());
                    }
                }
            }
        }
    }
    let (async_set, reason, maybe) = loop {
        let (async_set, reason) = async_closure(
            &async_seeds,
            &reverse_calls,
            &dispatch,
            &concrete,
            &sync,
            report_path.is_some(),
        );
        let maybe = MaybeAsync::new(&dispatch, &concrete, &async_set);
        let mut refused: Vec<(MethodKey, MethodKey)> = Vec::new();
        for k in &sync {
            for call in calls_whose_result_is_used(irs_by_key[k]) {
                let waits = if internal_classes.contains(call.0.as_str()) {
                    let decl = declaring(&call);
                    async_set.contains(&decl) || maybe.calls.contains_key(&decl)
                } else {
                    is_blocking_jdk_call(&call.0, &call.1, &call.2)
                };
                if waits {
                    refused.push((k.clone(), call));
                    break;
                }
            }
        }
        if refused.is_empty() {
            break (async_set, reason, maybe);
        }
        for (k, call) in refused {
            if explicit_sync.contains(&k) {
                eprintln!(
                    "warning: sync row {}.{}{} stays async: it uses the result of {}.{}{}, which waits",
                    k.0, k.1, k.2, call.0, call.1, call.2
                );
            }
            sync.remove(&k);
        }
    };
    // What a `sync` method starts without waiting for: worth knowing when choosing the rows.
    for k in &sync {
        if !explicit_sync.contains(k) {
            continue;
        }
        let mut detached: BTreeSet<MethodKey> = BTreeSet::new();
        for call in calls_in(irs_by_key[k], true) {
            if internal_classes.contains(call.0.as_str()) {
                let decl = declaring(&call);
                if async_set.contains(&decl) || maybe.calls.contains_key(&decl) {
                    detached.insert(decl);
                }
            }
        }
        for d in detached {
            eprintln!(
                "note: sync {}.{}{} does not wait for async {}.{}{}",
                k.0, k.1, k.2, d.0, d.1, d.2
            );
        }
    }
    if let (Some(path), Some(seeds)) = (&report_path, &report_seeds) {
        write_async_report(
            Path::new(path),
            lifted_by_class,
            seeds,
            &async_set,
            &reason,
            &reverse_calls,
            &dispatch,
            &concrete,
            &maybe,
            &sync,
        );
    }
    // Synchronous wrappers around ThreadLocal or a reentrant lock also observe their caller's
    // fiber. Only callers that already suspend need emitted fiber restoration.
    let mut work: Vec<_> = reverse_calls
        .keys()
        .filter(|(c, n, _)| uses_current_fiber(c, n))
        .cloned()
        .collect();
    let mut seen = BTreeSet::new();
    while let Some(key) = work.pop() {
        if !seen.insert(key.clone()) {
            continue;
        }
        if async_set.contains(&key) {
            monitor_seeds.insert(key.clone());
        }
        for decl in dispatch.declarations_reaching(&key) {
            if let Some(callers) = reverse_calls.get(decl) {
                work.extend(callers.iter().cloned());
            }
        }
    }

    let mut monitor_set: BTreeSet<MethodKey> = BTreeSet::new();
    let mut mon_worklist: Vec<MethodKey> = monitor_seeds
        .into_iter()
        .filter(|k| async_set.contains(k))
        .collect();
    while let Some(key) = mon_worklist.pop() {
        if !async_set.contains(&key) || !monitor_set.insert(key.clone()) {
            continue;
        }
        // Anything that may call it (directly or through a virtual call that can land on it)
        // must restore its fiber after each await, or the monitor sees the wrong owner.
        for decl in dispatch.declarations_reaching(&key) {
            if let Some(callers) = reverse_calls.get(decl) {
                for c in callers {
                    if async_set.contains(c) && !monitor_set.contains(c) {
                        mon_worklist.push(c.clone());
                    }
                }
            }
        }
        for rel in families.family(&key) {
            if async_set.contains(rel) && !monitor_set.contains(rel) {
                mon_worklist.push(rel.clone());
            }
        }
    }

    let mut maybe = maybe;
    maybe.mark_conditional_bodies(mappings, resolver, &dispatch, &async_set);
    maybe.sync = sync.clone();
    (async_set, monitor_set, maybe, sync)
}

/// Diagnostic for `LAZARUS_ASYNC_REPORT=<file>`: why each method is async, which blocking JDK
/// calls seed the set, how calls into mixed families await, and how large the set would be
/// without each kind of seed (what making that kind of call synchronous in the runtime would buy).
#[allow(clippy::too_many_arguments)]
fn write_async_report(
    path: &Path,
    lifted_by_class: &[Vec<IrMethod>],
    seeds: &BTreeSet<(String, String, String)>,
    async_set: &BTreeSet<(String, String, String)>,
    reason: &BTreeMap<(String, String, String), String>,
    reverse_calls: &BTreeMap<(String, String, String), BTreeSet<(String, String, String)>>,
    dispatch: &DispatchSets,
    concrete: &BTreeSet<(String, String, String)>,
    maybe: &MaybeAsync,
    sync: &BTreeSet<(String, String, String)>,
) {
    type MethodKey = (String, String, String);
    let mut out = String::new();
    let total: usize = lifted_by_class.iter().map(Vec::len).sum();

    // Seed APIs, found by searching each seed method's IR for the blocking calls.
    const APIS: &[(&str, &str, &str)] = &[
        ("sleep", "java/lang/Thread", "sleep"),
        ("join", "java/lang/Thread", "join"),
        ("wait", "java/lang/Object", "wait"),
        ("stream", "java/io/InputStream", "read"),
        ("stream", "java/io/FilterInputStream", "read"),
        ("stream", "java/io/BufferedInputStream", "read"),
        ("stream", "java/io/DataInputStream", "read"),
        ("file", "java/io/RandomAccessFile", "read"),
        ("net", "java/net/Socket", "<init>"),
        ("net", "java/net/URL", "open"),
        ("net", "java/net/URLConnection", ""),
        ("media", "java/awt/MediaTracker", "waitFor"),
    ];
    let mut seed_groups: BTreeMap<MethodKey, BTreeSet<&str>> = BTreeMap::new();
    for irs in lifted_by_class {
        for ir in irs {
            let key = (
                ir.class_name.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            if !seeds.contains(&key) {
                continue;
            }
            let dump = format!("{:?}", ir.blocks);
            for (group, owner, name) in APIS {
                let needle = format!("owner: \"{owner}\", name: \"{name}");
                let needle2 = format!("class: \"{owner}\"");
                if dump.contains(&needle) || (*name == "<init>" && dump.contains(&needle2)) {
                    seed_groups.entry(key.clone()).or_default().insert(group);
                }
            }
        }
    }

    let n_if_promise = maybe
        .calls
        .values()
        .filter(|c| **c == CallAwait::IfPromise)
        .count();
    let n_always = maybe
        .calls
        .values()
        .filter(|c| **c == CallAwait::Always)
        .count();
    let _ = writeln!(out, "methods lifted: {total}");
    let _ = writeln!(out, "async: {}", async_set.len());
    let _ = writeln!(
        out,
        "virtual declarations whose calls await always: {n_always}, only on a Promise: {n_if_promise}"
    );
    let _ = writeln!(
        out,
        "synchronous methods declared T | Promise<T>: {}",
        maybe.returns.len()
    );
    let _ = writeln!(out, "seed methods: {}", seeds.len());
    let _ = writeln!(out, "synchronous by `sync` rows: {}", sync.len());
    for k in sync {
        let _ = writeln!(out, "  {}.{}{}", k.0, k.1, k.2);
    }
    let _ = writeln!(out, "\nseed methods and their blocking calls:");
    for k in seeds {
        let groups: Vec<&str> = seed_groups
            .get(k)
            .map(|g| g.iter().copied().collect())
            .unwrap_or_default();
        let _ = writeln!(out, "  {}.{}{}  [{}]", k.0, k.1, k.2, groups.join(","));
    }
    let _ = writeln!(
        out,
        "\nasync if a kind of blocking call were synchronous (seeds of only that kind dropped):"
    );
    let all_groups: BTreeSet<&str> = APIS.iter().map(|a| a.0).collect();
    for g in &all_groups {
        let kept: BTreeSet<MethodKey> = seeds
            .iter()
            .filter(|k| {
                seed_groups
                    .get(*k)
                    .is_none_or(|gs| gs.iter().any(|x| x != g))
            })
            .cloned()
            .collect();
        let (set, _) = async_closure(&kept, reverse_calls, dispatch, concrete, sync, false);
        let _ = writeln!(out, "  without {g:7}: {}", set.len());
    }

    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for k in async_set {
        let r = reason.get(k).map(String::as_str).unwrap_or("?");
        *kinds.entry(r.split(' ').next().unwrap_or("?")).or_default() += 1;
    }
    let _ = writeln!(out, "\nwhy async, first reason found:");
    for (k, n) in &kinds {
        let _ = writeln!(out, "  {n:5}  {k}");
    }
    let _ = writeln!(out, "\nall async methods with reasons:");
    for k in async_set {
        let _ = writeln!(
            out,
            "  {}.{}{}  <- {}",
            k.0,
            k.1,
            k.2,
            reason.get(k).map(String::as_str).unwrap_or("?")
        );
    }
    let _ = std::fs::write(path, out);
}

fn stmts_contain_this_or_super_init(stmts: &[StructuredStmt]) -> bool {
    for s in stmts {
        match s {
            StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Special,
                method,
                receiver: Some(recv),
                ..
            })) if method.name == "<init>" && matches!(recv.as_ref(), IrExpr::This(_)) => {
                if method.owner != "java/lang/Object" {
                    return true;
                }
            }
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if stmts_contain_this_or_super_init(then_body)
                    || stmts_contain_this_or_super_init(else_body)
                {
                    return true;
                }
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                if stmts_contain_this_or_super_init(body) {
                    return true;
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                if stmts_contain_this_or_super_init(std::slice::from_ref(body.as_ref())) {
                    return true;
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                if cases
                    .iter()
                    .any(|(_, b)| stmts_contain_this_or_super_init(b))
                    || stmts_contain_this_or_super_init(default)
                {
                    return true;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if stmts_contain_this_or_super_init(try_body)
                    || catches
                        .iter()
                        .any(|c| stmts_contain_this_or_super_init(&c.body))
                {
                    return true;
                }
            }
            StructuredStmt::Dispatch { .. } => return true,
            _ => {}
        }
    }
    false
}

fn are_ctors_runtime_disambiguable(ctors: &[NativeCtorEntry]) -> bool {
    for i in 0..ctors.len() {
        for j in (i + 1)..ctors.len() {
            if ctors[i].params.len() != ctors[j].params.len() {
                continue;
            }
            let distinguishable =
                ctors[i]
                    .params
                    .iter()
                    .zip(ctors[j].params.iter())
                    .any(|((_, a), (_, b))| {
                        ParamRuntimeTag::from_field_type(a) != ParamRuntimeTag::from_field_type(b)
                    });
            if !distinguishable {
                return false;
            }
        }
    }
    true
}

fn kept_arg_count(mref: &MemberRef, args: &[IrExpr], dropped_params: &DroppedParamsMap) -> usize {
    let dset = dropped_params.get(&(
        mref.owner.clone(),
        mref.name.clone(),
        mref.descriptor.clone(),
    ));
    (0..args.len())
        .filter(|i| dset.is_none_or(|s| !s.contains(i)))
        .count()
}

fn collect_remaining_allocs_expr(e: &IrExpr, out: &mut HashSet<String>) {
    match e {
        IrExpr::Alloc(cls) => {
            out.insert(cls.clone());
        }
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            collect_remaining_allocs_expr(lhs, out);
            collect_remaining_allocs_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => collect_remaining_allocs_expr(operand, out),
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_remaining_allocs_expr(r, out);
            }
            for a in args {
                collect_remaining_allocs_expr(a, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_remaining_allocs_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_remaining_allocs_cond(cond, out);
            collect_remaining_allocs_expr(then_expr, out);
            collect_remaining_allocs_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_remaining_allocs_cond(c: &IrCondition, out: &mut HashSet<String>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_remaining_allocs_expr(lhs, out);
            collect_remaining_allocs_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_remaining_allocs_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_remaining_allocs_cond(a, out);
            collect_remaining_allocs_cond(b, out);
        }
    }
}

fn collect_remaining_allocs(lifted_by_class: &[Vec<IrMethod>]) -> HashSet<String> {
    let mut out = HashSet::new();
    for irs in lifted_by_class {
        for m in irs {
            for b in &m.blocks {
                for s in &b.stmts {
                    match s {
                        IrStmt::AssignLocal { value, .. }
                        | IrStmt::AssignTemp { value, .. }
                        | IrStmt::AssignStackReg { value, .. }
                        | IrStmt::PutStatic { value, .. }
                        | IrStmt::Expr(value)
                        | IrStmt::MonitorEnter(value)
                        | IrStmt::MonitorExit(value) => {
                            collect_remaining_allocs_expr(value, &mut out)
                        }
                        IrStmt::ArrayStore {
                            array,
                            index,
                            value,
                            ..
                        } => {
                            collect_remaining_allocs_expr(array, &mut out);
                            collect_remaining_allocs_expr(index, &mut out);
                            collect_remaining_allocs_expr(value, &mut out);
                        }
                        IrStmt::PutField {
                            receiver, value, ..
                        } => {
                            collect_remaining_allocs_expr(receiver, &mut out);
                            collect_remaining_allocs_expr(value, &mut out);
                        }
                    }
                }
            }
        }
    }
    out
}

fn compute_ctor_plans(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    async_methods: &BTreeSet<(String, String, String)>,
    dropped_params: &DroppedParamsMap,
) -> HashMap<String, ClassCtorPlan> {
    struct CtorCand {
        desc: String,
        init_ts_name: String,
        params: Vec<(usize, FieldType)>,
        is_async: bool,
        native_ok: bool,
        super_init_desc: Option<String>,
        super_args_empty: bool,
        body: Vec<StructuredStmt>,
        /// the local holding each kept parameter
        param_locals: Vec<LocalVar>,
    }

    /// The body without its closing `return;`.
    fn body_of(c: &CtorCand) -> &[StructuredStmt] {
        match c.body.as_slice() {
            [rest @ .., StructuredStmt::Return(None)] => rest,
            all => all,
        }
    }

    /// A derived JS class installs its fields after `super` returns. Its base constructor
    /// may initialize its own fields, but must not expose the partially initialized receiver.
    fn supports_direct_construction(
        cf: &ClassFile,
        candidates: &[CtorCand],
        has_subclasses: bool,
    ) -> bool {
        let [ctor] = candidates else {
            return false;
        };
        if !ctor.native_ok {
            return false;
        }
        !has_subclasses
            || body_of(ctor).iter().all(|stmt| match stmt {
                StructuredStmt::Ir(IrStmt::PutField {
                    field,
                    receiver: IrExpr::This(_),
                    value,
                }) => {
                    field.owner == cf.this_class
                        && (matches!(value, IrExpr::Local(..)) || value.is_pure_atom())
                }
                StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method,
                    ..
                })) => method.name == "<init>" && cf.super_class.as_ref() == Some(&method.owner),
                _ => false,
            })
    }

    /// Folds a class's constructors into the one with the most parameters, when each of the
    /// others is that one called with its own parameters first and fixed values for the rest:
    /// either it says so (`this(a, 0)`), or it does nothing the longer one would not also do
    /// given each parameter's default value (it only copies them into fields holding theirs).
    /// Returns that constructor, the folded ones and the defaults of its parameters.
    fn fold_ctors(
        cf: &ClassFile,
        cands: &[CtorCand],
    ) -> Option<(usize, Vec<String>, Vec<Option<CtorDefault>>, bool)> {
        let n = cands.iter().map(|c| c.params.len()).max()?;
        let mut longest = cands
            .iter()
            .enumerate()
            .filter(|(_, c)| c.params.len() == n);
        let (main, p) = longest.next()?;
        if longest.next().is_some() || !p.native_ok || !p.super_args_empty || p.is_async {
            return None;
        }
        let zero_kind = |ft: &FieldType| match ft {
            FieldType::Base(BaseType::Long) => 1,
            FieldType::Base(BaseType::Boolean) => 2,
            FieldType::Base(_) => 0,
            _ => 3,
        };
        let zero_of = |ft: &FieldType| match ft {
            FieldType::Base(BaseType::Long) => IrExpr::LongConst(0),
            FieldType::Base(BaseType::Float) => IrExpr::FloatConst(0.0),
            FieldType::Base(BaseType::Double) => IrExpr::DoubleConst(0.0),
            FieldType::Base(_) => IrExpr::IntConst(0),
            _ => IrExpr::Null,
        };
        // `this(q0, .., qm-1, e..)`
        let delegation = |q: &CtorCand| -> Option<Vec<CtorDefault>> {
            let [
                StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method,
                    receiver: Some(r),
                    args,
                    ..
                })),
            ] = body_of(q)
            else {
                return None;
            };
            if method.name != "<init>"
                || method.owner != cf.this_class
                || method.descriptor != p.desc
                || !matches!(r.as_ref(), IrExpr::This(_))
            {
                return None;
            }
            let m = q.params.len();
            let mut out = Vec::new();
            for (j, (orig, _)) in p.params.iter().enumerate() {
                let a = args.get(*orig)?;
                if j < m {
                    if !matches!(a, IrExpr::Local(lv, _) if *lv == q.param_locals[j]) {
                        return None;
                    }
                    continue;
                }
                out.push(match a {
                    IrExpr::IntConst(_)
                    | IrExpr::LongConst(_)
                    | IrExpr::FloatConst(_)
                    | IrExpr::DoubleConst(_)
                    | IrExpr::StringConst(_)
                    | IrExpr::Null => CtorDefault::Const(a.clone()),
                    IrExpr::Local(lv, _) => {
                        CtorDefault::Param(q.param_locals.iter().position(|l| l == lv)?)
                    }
                    _ => return None,
                });
            }
            Some(out)
        };
        // a no-argument constructor doing what the longer one does before copying its parameters
        // into fields that still hold their defaults
        let empty = |q: &CtorCand| -> Option<Vec<CtorDefault>> {
            if !q.params.is_empty() {
                return None;
            }
            let (qb, pb) = (body_of(q), body_of(p));
            if pb.len() < qb.len() || pb[..qb.len()] != *qb {
                return None;
            }
            let set_before = |name: &str| {
                qb.iter().any(|s| {
                    matches!(s, StructuredStmt::Ir(IrStmt::PutField { field, .. }) if field.name == name)
                })
            };
            let mut copied = HashSet::new();
            for s in &pb[qb.len()..] {
                let StructuredStmt::Ir(IrStmt::PutField {
                    receiver: IrExpr::This(_),
                    field,
                    value: IrExpr::Local(lv, _),
                }) = s
                else {
                    return None;
                };
                let j = p.param_locals.iter().position(|l| l == lv)?;
                let own = cf.fields.iter().any(|f| {
                    !f.access_flags.is_static()
                        && f.name == field.name
                        && f.descriptor == field.descriptor
                });
                let ft = parse_field_descriptor(&field.descriptor).ok()?;
                if field.owner != cf.this_class
                    || !own
                    || set_before(&field.name)
                    || !copied.insert(field.name.clone())
                    || zero_kind(&ft) != zero_kind(&p.params[j].1)
                {
                    return None;
                }
            }
            Some(
                p.params
                    .iter()
                    .map(|(_, ft)| CtorDefault::Const(zero_of(ft)))
                    .collect(),
            )
        };
        let mut defaults: Vec<Option<CtorDefault>> = vec![None; n];
        let mut arities = HashSet::new();
        let mut folded = Vec::new();
        let mut all_fold = true;
        for (qi, q) in cands.iter().enumerate() {
            if qi == main {
                continue;
            }
            let m = q.params.len();
            if q.is_async
                || !arities.insert(m)
                || q.params.iter().zip(&p.params).any(|(a, b)| a.1 != b.1)
            {
                return None;
            }
            let Some(qd) = delegation(q).or_else(|| empty(q)) else {
                all_fold = false;
                break;
            };
            for (j, d) in (m..n).zip(qd) {
                match &defaults[j] {
                    None => defaults[j] = Some(d),
                    Some(e) if *e == d => {}
                    Some(_) => return None,
                }
            }
            folded.push(q.desc.clone());
        }
        if all_fold {
            return Some((main, folded, defaults, false));
        }
        // a constructor doing nothing beside one taking a single argument: that one, with its
        // body run only when the argument is passed
        if cands.len() != 2 || n != 1 {
            return None;
        }
        let q = &cands[1 - main];
        let (qb, pb) = (body_of(q), body_of(p));
        (q.params.is_empty() && !q.is_async && pb.len() > qb.len() && pb[..qb.len()] == *qb)
            .then(|| (main, vec![q.desc.clone()], vec![None], true))
    }

    let mut class_cands: HashMap<String, Vec<CtorCand>> = HashMap::new();
    let mut class_super: HashMap<String, Option<String>> = HashMap::new();
    let mut has_subclasses: HashSet<String> = HashSet::new();

    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        let sup = cf
            .super_class
            .as_deref()
            .filter(|&s| s != "java/lang/Object")
            .map(|s| s.to_string());
        if let Some(s) = &sup
            && internal_classes.contains(s)
        {
            has_subclasses.insert(s.clone());
        }
        class_super.insert(cf.this_class.clone(), sup.clone());

        if cf.access_flags.is_interface() {
            class_cands.insert(cf.this_class.clone(), Vec::new());
            continue;
        }

        let mut list = Vec::new();
        for (m, ir) in cf.methods.iter().zip(irs.iter()) {
            if m.name != "<init>" {
                continue;
            }
            let mkey = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
            let init_ts_name = resolver
                .methods
                .get(&mkey)
                .map(|r| r.ts_name.clone())
                .unwrap_or_else(|| format!("$init_{}_0", resolver.classes[&cf.this_class].ts_name));
            let is_async = async_methods.contains(&mkey);
            let dset = dropped_params.get(&mkey);
            let params: Vec<(usize, FieldType)> = ir
                .params
                .iter()
                .enumerate()
                .filter(|(idx, _)| dset.is_none_or(|s| !s.contains(idx)))
                .map(|(idx, p)| (idx, p.field_type.clone()))
                .collect();
            let structured = structure_method(ir);
            let is_dispatch = matches!(structured.as_slice(), [StructuredStmt::Dispatch { .. }]);

            let (native_ok, super_init_desc, super_args_empty) = if is_async || is_dispatch {
                (false, None, false)
            } else if let Some(sup_cls) = &sup {
                match structured.first() {
                    Some(StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
                        kind: InvokeKind::Special,
                        method,
                        receiver: Some(recv),
                        args,
                        ..
                    }))) if method.name == "<init>"
                        && method.owner == *sup_cls
                        && matches!(recv.as_ref(), IrExpr::This(_))
                        && !stmts_contain_this_or_super_init(&structured[1..]) =>
                    {
                        let no_args = kept_arg_count(method, args, dropped_params) == 0;
                        // A native super call runs before JS makes `this` available.
                        let forwards = args.iter().all(|a| {
                            matches!(a, IrExpr::Local(..))
                                || (a.is_pure_atom()
                                    && !matches!(a, IrExpr::This(_) | IrExpr::Temp(..)))
                        });
                        (
                            no_args || forwards,
                            Some(method.descriptor.clone()),
                            no_args,
                        )
                    }
                    _ => (false, None, false),
                }
            } else {
                (!stmts_contain_this_or_super_init(&structured), None, true)
            };

            let param_locals = params
                .iter()
                .map(|(idx, _)| {
                    let p = &ir.params[*idx];
                    LocalVar {
                        slot: p.slot,
                        bucket: p.ir_type.bucket(),
                    }
                })
                .collect();
            list.push(CtorCand {
                desc: m.descriptor.clone(),
                init_ts_name,
                params,
                is_async,
                native_ok,
                super_init_desc,
                super_args_empty,
                body: structured,
                param_locals,
            });
        }
        class_cands.insert(cf.this_class.clone(), list);
    }

    let remaining_allocs = collect_remaining_allocs(lifted_by_class);
    let mut called: HashSet<(String, String)> = HashSet::new();
    for m in lifted_by_class.iter().flatten() {
        let in_ctor = m.method_name == "<init>";
        for b in &m.blocks {
            let mut note = |e: &IrExpr| match e {
                IrExpr::NewObject {
                    class, ctor_desc, ..
                } => {
                    called.insert((class.clone(), ctor_desc.clone()));
                }
                IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method,
                    ..
                } if method.name == "<init>" && !(in_ctor && method.owner == m.class_name) => {
                    called.insert((method.owner.clone(), method.descriptor.clone()));
                }
                _ => {}
            };
            for st in &b.stmts {
                for e in fields::stmt_exprs(st) {
                    lazarus_ir::temps::visit_exprs_pub(e, &mut note);
                }
            }
            for e in fields::term_exprs(&b.terminator) {
                lazarus_ir::temps::visit_exprs_pub(e, &mut note);
            }
        }
    }

    // Sort classes top-down by inheritance depth so superclasses are planned before subclasses.
    let mut ordered: Vec<&ClassFile> = classes.iter().collect();
    ordered.sort_by_key(|cf| resolver.superclass_chain(&cf.this_class).len());

    // A required-argument base can dispense with its split allocator only if every
    // descendant can call its actual constructor. Check children before their parents.
    let mut split_subtrees = HashSet::new();
    for &cf in ordered.iter().rev() {
        let name = &cf.this_class;
        let direct = !remaining_allocs.contains(name)
            && supports_direct_construction(cf, &class_cands[name], has_subclasses.contains(name));
        if !direct || split_subtrees.contains(name) {
            split_subtrees.insert(name.clone());
            if let Some(parent) = &cf.super_class {
                split_subtrees.insert(parent.clone());
            }
        }
    }
    let mut direct_hierarchies = HashSet::new();
    let mut plans: HashMap<String, ClassCtorPlan> = HashMap::new();
    for cf in &ordered {
        if cf.access_flags.is_interface() {
            plans.insert(cf.this_class.clone(), ClassCtorPlan::DefaultEmpty);
            continue;
        }
        let cands = &class_cands[&cf.this_class];
        if cands.is_empty() {
            plans.insert(cf.this_class.clone(), ClassCtorPlan::DefaultEmpty);
            continue;
        }

        let sup_allows_zero = match class_super.get(&cf.this_class).and_then(|s| s.as_deref()) {
            None => true,
            Some(sup) if !internal_classes.contains(sup) => true,
            Some(sup) => plans
                .get(sup)
                .is_some_and(ClassCtorPlan::allows_zero_arg_super),
        };
        let has_unfolded_alloc = remaining_allocs.contains(&cf.this_class);

        let plan = if cands.len() == 1 {
            let c = &cands[0];
            let direct_hierarchy = !split_subtrees.contains(&cf.this_class)
                && class_super[&cf.this_class].as_ref().is_none_or(|parent| {
                    direct_hierarchies.contains(parent)
                        && c.super_init_desc
                            .as_ref()
                            .is_some_and(|desc| plans[parent].is_single_native_for(desc))
                });
            if direct_hierarchy {
                direct_hierarchies.insert(cf.this_class.clone());
            }
            let zero_arg_super = c.super_args_empty
                && sup_allows_zero
                && (!has_subclasses.contains(&cf.this_class) || c.params.is_empty());
            if c.native_ok && (zero_arg_super || direct_hierarchy) {
                if has_unfolded_alloc && !c.params.is_empty() {
                    // Keep 0-arg allocation + `$init_...` working for cross-block unfolded sites,
                    // while still supporting `new Class(args...)` at all folded sites.
                    ClassCtorPlan::OverloadedNative {
                        native_ctors: vec![NativeCtorEntry {
                            ctor_desc: c.desc.clone(),
                            init_ts_name: c.init_ts_name.clone(),
                            params: c.params.clone(),
                        }],
                        allow_zero_arg: true,
                    }
                } else {
                    ClassCtorPlan::SingleNative {
                        ctor_desc: c.desc.clone(),
                        is_zero_arg: c.params.is_empty(),
                        folded: Vec::new(),
                        defaults: Vec::new(),
                        optional: false,
                    }
                }
            } else {
                ClassCtorPlan::FactoryOnly
            }
        } else if let Some((main, folded, mut defaults, optional)) = fold_ctors(cf, cands)
            && !has_unfolded_alloc
            && sup_allows_zero
            && (!has_subclasses.contains(&cf.this_class)
                || (cands.iter().all(|c| {
                    c.params.is_empty()
                        || !called.contains(&(cf.this_class.clone(), c.desc.clone()))
                }) && (optional || defaults.first().is_some_and(Option::is_some))))
        {
            // trailing parameters no caller passes, which the body never reads, go
            let p = &cands[main];
            let passed = cands
                .iter()
                .filter(|c| called.contains(&(cf.this_class.clone(), c.desc.clone())))
                .map(|c| c.params.len())
                .max()
                .unwrap_or(0);
            let mut refs = BTreeMap::new();
            count_refs_stmts(
                &p.body,
                &mut refs,
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
            );
            for (j, d) in defaults.iter_mut().enumerate() {
                if j >= passed && d.is_some() && !refs.contains_key(&p.param_locals[j]) {
                    *d = Some(CtorDefault::Unused);
                }
            }
            ClassCtorPlan::SingleNative {
                ctor_desc: p.desc.clone(),
                is_zero_arg: optional || defaults.first().is_some_and(Option::is_some),
                folded,
                defaults,
                optional,
            }
        } else {
            let native_ctors: Vec<NativeCtorEntry> = cands
                .iter()
                .filter(|c| c.native_ok && c.super_args_empty && sup_allows_zero)
                .map(|c| NativeCtorEntry {
                    ctor_desc: c.desc.clone(),
                    init_ts_name: c.init_ts_name.clone(),
                    params: c.params.clone(),
                })
                .collect();
            let has_non_native = cands
                .iter()
                .any(|c| c.is_async || !c.native_ok || !c.super_args_empty);
            let need_zero =
                has_non_native || has_subclasses.contains(&cf.this_class) || has_unfolded_alloc;
            let zero_collision = need_zero && native_ctors.iter().any(|e| e.params.is_empty());
            if !native_ctors.is_empty()
                && !zero_collision
                && are_ctors_runtime_disambiguable(&native_ctors)
            {
                ClassCtorPlan::OverloadedNative {
                    native_ctors,
                    allow_zero_arg: need_zero,
                }
            } else {
                ClassCtorPlan::FactoryOnly
            }
        };
        plans.insert(cf.this_class.clone(), plan);
    }

    plans
}

fn collect_expr_value_deps(
    e: &IrExpr,
    internal_classes: &BTreeSet<String>,
    out: &mut HashSet<String>,
) {
    match e {
        IrExpr::Alloc(cls) | IrExpr::NewObject { class: cls, .. } => {
            if internal_classes.contains(cls) {
                out.insert(cls.clone());
            }
            if let IrExpr::NewObject { args, .. } = e {
                for a in args {
                    collect_expr_value_deps(a, internal_classes, out);
                }
            }
        }
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            if internal_classes.contains(&field.owner) {
                out.insert(field.owner.clone());
            }
        }
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if *kind == InvokeKind::Static && internal_classes.contains(&method.owner) {
                out.insert(method.owner.clone());
            }
            if let Some(r) = receiver {
                collect_expr_value_deps(r, internal_classes, out);
            }
            for a in args {
                collect_expr_value_deps(a, internal_classes, out);
            }
        }
        IrExpr::CheckCast { expr, target } | IrExpr::InstanceOf { expr, target } => {
            if let IrType::Ref(cls) = target
                && internal_classes.contains(cls)
            {
                out.insert(cls.clone());
            }
            collect_expr_value_deps(expr, internal_classes, out);
        }
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            collect_expr_value_deps(lhs, internal_classes, out);
            collect_expr_value_deps(rhs, internal_classes, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        } => collect_expr_value_deps(operand, internal_classes, out),
        IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_expr_value_deps(a, internal_classes, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_cond_value_deps(cond, internal_classes, out);
            collect_expr_value_deps(then_expr, internal_classes, out);
            collect_expr_value_deps(else_expr, internal_classes, out);
        }
        _ => {}
    }
}

fn collect_cond_value_deps(
    c: &IrCondition,
    internal_classes: &BTreeSet<String>,
    out: &mut HashSet<String>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_expr_value_deps(lhs, internal_classes, out);
            collect_expr_value_deps(rhs, internal_classes, out);
        }
        IrCondition::IsNull { expr, .. } => collect_expr_value_deps(expr, internal_classes, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_cond_value_deps(a, internal_classes, out);
            collect_cond_value_deps(b, internal_classes, out);
        }
    }
}

fn collect_method_value_deps(
    m: &IrMethod,
    internal_classes: &BTreeSet<String>,
    out: &mut HashSet<String>,
) {
    for b in &m.blocks {
        for edge in &b.exception_edges {
            if let Some(ct) = &edge.catch_type
                && internal_classes.contains(ct)
            {
                out.insert(ct.clone());
            }
        }
        for s in &b.stmts {
            match s {
                IrStmt::PutStatic { field, value } => {
                    if internal_classes.contains(&field.owner) {
                        out.insert(field.owner.clone());
                    }
                    collect_expr_value_deps(value, internal_classes, out);
                }
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::Expr(value)
                | IrStmt::MonitorEnter(value)
                | IrStmt::MonitorExit(value) => {
                    collect_expr_value_deps(value, internal_classes, out);
                }
                IrStmt::ArrayStore {
                    array,
                    index,
                    value,
                    ..
                } => {
                    collect_expr_value_deps(array, internal_classes, out);
                    collect_expr_value_deps(index, internal_classes, out);
                    collect_expr_value_deps(value, internal_classes, out);
                }
                IrStmt::PutField {
                    receiver, value, ..
                } => {
                    collect_expr_value_deps(receiver, internal_classes, out);
                    collect_expr_value_deps(value, internal_classes, out);
                }
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => {
                collect_cond_value_deps(cond, internal_classes, out);
            }
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => {
                collect_expr_value_deps(expr, internal_classes, out);
            }
            _ => {}
        }
    }
}

/// Replaces each argument passed to a dropped parameter (which the emitter leaves out) with a
/// constant of its type, then removes assignments whose last use was in those arguments.
fn blank_dropped_args(
    lifted_by_class: &mut [Vec<IrMethod>],
    dropped_params: &DroppedParamsMap,
    internal_classes: &BTreeSet<String>,
    hierarchy: &ClassHierarchy,
) -> bool {
    fn blank(ft: &FieldType) -> IrExpr {
        match ft {
            FieldType::Base(BaseType::Long) => IrExpr::LongConst(0),
            FieldType::Base(BaseType::Float) => IrExpr::FloatConst(0.0),
            FieldType::Base(BaseType::Double) => IrExpr::DoubleConst(0.0),
            FieldType::Base(_) => IrExpr::IntConst(0),
            _ => IrExpr::Null,
        }
    }
    fn blank_args(args: &mut [IrExpr], key: MethodKey, dropped_params: &DroppedParamsMap) -> bool {
        let Some(dropped) = dropped_params.get(&key) else {
            return false;
        };
        let Ok(md) = parse_method_descriptor(&key.2) else {
            return false;
        };
        let mut changed = false;
        for &i in dropped {
            if let (Some(a), Some(ft)) = (args.get_mut(i), md.params.get(i)) {
                let b = blank(ft);
                if *a != b {
                    *a = b;
                    changed = true;
                }
            }
        }
        changed
    }
    let mut changed = false;
    for m in lifted_by_class.iter_mut().flatten() {
        let mut method_changed = false;
        let mut visit = |e: &mut IrExpr| match e {
            IrExpr::Invoke { method, args, .. } if internal_classes.contains(&method.owner) => {
                let key = (
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                );
                method_changed |= blank_args(args, key, dropped_params);
            }
            IrExpr::NewObject {
                class,
                ctor_desc,
                args,
            } if internal_classes.contains(class) => {
                let key = (class.clone(), "<init>".to_string(), ctor_desc.clone());
                method_changed |= blank_args(args, key, dropped_params);
            }
            _ => {}
        };
        for b in &mut m.blocks {
            for s in &mut b.stmts {
                for e in lazarus_ir::temps::stmt_exprs_mut(s) {
                    lazarus_ir::temps::visit_exprs_mut(e, &mut visit);
                }
            }
            lazarus_ir::temps::term_visit_mut(&mut b.terminator, &mut visit);
        }
        if method_changed {
            lazarus_ir::deobf::prune_unused_assignments(m, hierarchy);
            changed = true;
        }
    }
    changed
}

fn val_graph_can_reach(
    graph: &HashMap<String, HashSet<String>>,
    start: &str,
    target: &str,
) -> bool {
    let mut visited: HashSet<&str> = HashSet::new();
    let mut q: std::collections::VecDeque<&str> = std::collections::VecDeque::new();
    visited.insert(start);
    q.push_back(start);
    while let Some(u) = q.pop_front() {
        if let Some(nexts) = graph.get(u) {
            for v in nexts {
                if v == target {
                    return true;
                }
                if visited.insert(v.as_str()) {
                    q.push_back(v.as_str());
                }
            }
        }
    }
    false
}

fn stmts_contain_return(stmts: &[StructuredStmt]) -> bool {
    for s in stmts {
        match s {
            StructuredStmt::Return(_) | StructuredStmt::ReturnBool(_) => return true,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if stmts_contain_return(then_body) || stmts_contain_return(else_body) {
                    return true;
                }
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                if stmts_contain_return(body) {
                    return true;
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                if stmts_contain_return(std::slice::from_ref(body.as_ref())) {
                    return true;
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                if cases.iter().any(|(_, b)| stmts_contain_return(b))
                    || stmts_contain_return(default)
                {
                    return true;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if stmts_contain_return(try_body)
                    || catches.iter().any(|c| stmts_contain_return(&c.body))
                {
                    return true;
                }
            }
            StructuredStmt::Dispatch { .. } => return true,
            _ => {}
        }
    }
    false
}

/// The applet's `static provideLoaderApplet(Applet)` (on it or a superclass), as TypeScript class
/// and method names: Jagex's loader calls it by name, so it survives obfuscation. Should a
/// mapping have moved it off the applet's chain, the only such method in the client is it.
fn find_loader_applet_provider(
    classes: &[ClassFile],
    resolver: &NameResolver,
    applet_obf: &str,
) -> Option<(String, String)> {
    fn provides(cf: &ClassFile) -> Option<&MethodInfo> {
        cf.methods.iter().find(|m| {
            m.access_flags.is_static()
                && m.name == "provideLoaderApplet"
                && m.descriptor == "(Ljava/applet/Applet;)V"
        })
    }
    let named = |cls: &str, m: &MethodInfo| {
        let rm = resolver
            .methods
            .get(&(cls.to_owned(), m.name.clone(), m.descriptor.clone()))?;
        Some((
            resolver.classes.get(cls)?.ts_name.clone(),
            rm.ts_name.clone(),
        ))
    };
    let mut chain = vec![applet_obf.to_string()];
    chain.extend(resolver.superclass_chain(applet_obf).iter().cloned());
    for cls in &chain {
        if let Some(cf) = classes.iter().find(|c| &c.this_class == cls)
            && let Some(m) = provides(cf)
        {
            return named(cls, m);
        }
    }
    let mut anywhere = classes.iter().filter_map(|cf| Some((cf, provides(cf)?)));
    match (anywhere.next(), anywhere.next()) {
        (Some((cf, m)), None) => named(&cf.this_class, m),
        _ => None,
    }
}

#[cfg(test)]
mod loader_applet_tests {
    use super::*;
    use lazarus_mapping::MappingSet;

    fn class(name: &str, super_class: &str, provides: bool) -> ClassFile {
        ClassFile {
            minor_version: 0,
            major_version: 50,
            constant_pool: ConstantPool { entries: vec![] },
            access_flags: AccessFlags(AccessFlags::PUBLIC),
            this_class: name.into(),
            super_class: Some(super_class.into()),
            interfaces: vec![],
            fields: vec![],
            methods: provides
                .then(|| MethodInfo {
                    access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::STATIC),
                    name: "provideLoaderApplet".into(),
                    descriptor: "(Ljava/applet/Applet;)V".into(),
                    code: None,
                    exceptions: vec![],
                    signature: None,
                })
                .into_iter()
                .collect(),
            source_file: None,
            signature: None,
            inner_classes: vec![],
        }
    }

    #[test]
    fn finds_provide_loader_applet_on_the_applets_superclass() {
        let classes = [
            class("client", "km", false),
            class("km", "java/applet/Applet", true),
            class("lt", "java/lang/Object", false),
        ];
        let resolver = NameResolver::build(&classes, &MappingSet::default());
        let (cls, _) = find_loader_applet_provider(&classes, &resolver, "client").unwrap();
        assert_eq!(cls, resolver.classes["km"].ts_name);
    }

    #[test]
    fn finds_provide_loader_applet_moved_off_the_applets_chain() {
        let classes = [
            class("client", "km", false),
            class("km", "java/applet/Applet", false),
            class("lt", "java/lang/Object", true),
        ];
        let resolver = NameResolver::build(&classes, &MappingSet::default());
        let (cls, _) = find_loader_applet_provider(&classes, &resolver, "client").unwrap();
        assert_eq!(cls, resolver.classes["lt"].ts_name);
    }
}

/// The client classes reflection can ask about (see `Class.describe` in the runtime): those named
/// by class literals or Class.forName, the classes of their fields, and every supertype of those,
/// so `getDeclaredFields`, `Field.getType` and `isAssignableFrom` answer as on a JVM.
fn collect_reflect_described(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    internal_classes: &BTreeSet<String>,
) -> BTreeSet<String> {
    let by_name: HashMap<&str, &ClassFile> =
        classes.iter().map(|c| (c.this_class.as_str(), c)).collect();
    let mut seeds: BTreeSet<String> = gather_class_name_literals(lifted_by_class)
        .into_iter()
        .map(|l| l.trim_start_matches(CLASS_LITERAL_TAG).replace('.', "/"))
        .filter(|c| internal_classes.contains(c))
        .collect();
    let field_types: Vec<String> = seeds
        .iter()
        .filter_map(|c| by_name.get(c.as_str()))
        .flat_map(|cf| cf.fields.iter())
        .filter_map(|f| {
            f.descriptor
                .strip_prefix('L')
                .and_then(|d| d.strip_suffix(';'))
        })
        .filter(|c| internal_classes.contains(*c))
        .map(str::to_string)
        .collect();
    seeds.extend(field_types);
    let mut out = BTreeSet::new();
    let mut queue: Vec<String> = seeds.into_iter().collect();
    while let Some(c) = queue.pop() {
        if !out.insert(c.clone()) {
            continue;
        }
        if let Some(cf) = by_name.get(c.as_str()) {
            for sup in cf.super_class.iter().chain(cf.interfaces.iter()) {
                if internal_classes.contains(sup) {
                    queue.push(sup.clone());
                }
            }
        }
    }
    out
}

/// The method names client code looks up reflectively: the string constants of every method that
/// calls `Class.getDeclaredMethod` or `Class.getMethod`. Reflection-described classes publish
/// their methods of these names (`Class.describe`'s `methods`). The obfuscator keeps the names of
/// what is reached by reflection, so constants as short as its names (`"d"`) are passed over.
fn collect_reflect_method_names(classes: &[ClassFile]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for cf in classes {
        let pool = &cf.constant_pool;
        for m in &cf.methods {
            let Some(code) = &m.code else { continue };
            let mut looks_up = false;
            for insn in &code.instructions {
                if let lazarus_classfile::Instruction::InvokeVirtual(idx) = &insn.op
                    && let Ok(r) = pool.method_ref(*idx)
                    && r.owner == "java/lang/Class"
                {
                    match r.name.as_str() {
                        "getMethod" | "getDeclaredMethod" => looks_up = true,
                        // Class.getEnumConstants obtains the enum's static values() method.
                        "getEnumConstants" => {
                            out.insert("values".to_string());
                        }
                        _ => {}
                    }
                }
            }
            if !looks_up {
                continue;
            }
            for insn in &code.instructions {
                if let lazarus_classfile::Instruction::Ldc(idx) = &insn.op
                    && let Some(lazarus_classfile::ConstantPoolEntry::String { string_index }) =
                        pool.get(*idx)
                    && let Ok(name) = pool.utf8(*string_index)
                    && name.len() > 2
                {
                    out.insert(name.to_string());
                }
            }
        }
    }
    out
}

/// Internal interfaces that some method `checkcast`s or `instanceof`s. TypeScript interfaces do
/// not exist at runtime, so each of these gets a same-named token value (`interfaceToken`) and
/// every class implementing it marks its prototype (`markInterfaces`).
fn collect_runtime_interfaces(classes: &[ClassFile]) -> BTreeSet<String> {
    let interfaces: BTreeSet<&str> = classes
        .iter()
        .filter(|c| c.access_flags.is_interface())
        .map(|c| c.this_class.as_str())
        .collect();
    // The Java collection implementations check natural ordering and Map.Entry equality.
    let mut out = BTreeSet::from([COMPARABLE.to_string(), "java/util/Map$Entry".to_string()]);
    for cf in classes {
        for m in &cf.methods {
            let Some(code) = &m.code else { continue };
            for insn in &code.instructions {
                let idx = match &insn.op {
                    lazarus_classfile::Instruction::CheckCast(idx)
                    | lazarus_classfile::Instruction::InstanceOf(idx) => *idx,
                    _ => continue,
                };
                if let Ok(name) = cf.constant_pool.class_name(idx)
                    && (interfaces.contains(name) || jdk_map::is_jdk_runtime_interface(name))
                {
                    out.insert(name.to_string());
                }
            }
        }
    }
    out
}

/// Interface methods have an erased instance type, but Java static members need a value owner.
fn interface_has_statics(cf: &ClassFile) -> bool {
    cf.access_flags.is_interface()
        && (!cf.fields.is_empty() || cf.methods.iter().any(|m| m.access_flags.is_static()))
}

/// Java lets an abstract class leave interface methods implicit. Declare them before name
/// resolution so TypeScript and every overriding subclass share the same signature.
fn declare_inherited_abstract_methods(classes: &mut [ClassFile]) -> BTreeMap<MethodKey, String> {
    let mut origins = BTreeMap::new();
    let by_name: HashMap<_, _> = classes
        .iter()
        .enumerate()
        .map(|(i, c)| (c.this_class.clone(), i))
        .collect();
    let parents = |c: &ClassFile| c.super_class.as_ref().and_then(|p| by_name.get(p)).copied();
    let mut order: Vec<_> = (0..classes.len())
        .filter(|&i| {
            classes[i].access_flags.is_abstract()
                && !classes[i].access_flags.is_interface()
                && !classes[i].interfaces.is_empty()
        })
        .collect();
    order.sort_by_key(|&i| std::iter::successors(Some(i), |&j| parents(&classes[j])).count());
    for i in order {
        let mut defined: HashSet<_> = std::iter::successors(Some(i), |&j| parents(&classes[j]))
            .flat_map(|j| {
                classes[j]
                    .methods
                    .iter()
                    .filter(|m| !m.access_flags.is_static() && !m.access_flags.is_private())
                    .map(|m| (m.name.clone(), m.descriptor.clone()))
            })
            .collect();
        let mut todo = classes[i].interfaces.clone();
        let mut seen = HashSet::new();
        while let Some(iface) = todo.pop() {
            if !seen.insert(iface.clone()) {
                continue;
            }
            let signatures = if let Some(&it) = by_name.get(&iface) {
                todo.extend_from_slice(&classes[it].interfaces);
                classes[it]
                    .methods
                    .iter()
                    .filter(|m| m.access_flags.is_abstract())
                    .map(|m| (m.name.clone(), m.descriptor.clone()))
                    .collect::<Vec<_>>()
            } else if iface == "java/util/Comparator" {
                vec![(
                    "compare".into(),
                    "(Ljava/lang/Object;Ljava/lang/Object;)I".into(),
                )]
            } else if iface == "java/lang/Iterable" {
                vec![("iterator".into(), "()Ljava/util/Iterator;".into())]
            } else if iface == "java/lang/Runnable" {
                vec![("run".into(), "()V".into())]
            } else {
                continue;
            };
            for (name, descriptor) in signatures {
                if defined.insert((name.clone(), descriptor.clone())) {
                    origins.insert(
                        (
                            classes[i].this_class.clone(),
                            name.clone(),
                            descriptor.clone(),
                        ),
                        iface.clone(),
                    );
                    classes[i].methods.push(MethodInfo {
                        name,
                        descriptor,
                        access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::ABSTRACT),
                        code: None,
                        exceptions: vec![],
                        signature: None,
                    });
                }
            }
        }
    }
    origins
}

/// Classes whose members native code may look up through JNI: those declaring native methods,
/// their superclasses, and the classes their natives take or return.
fn collect_jni_classes(classes: &[ClassFile], resolver: &NameResolver) -> BTreeSet<String> {
    let internal: BTreeSet<&str> = classes.iter().map(|c| c.this_class.as_str()).collect();
    let mut out = BTreeSet::new();
    for cf in classes {
        let natives: Vec<&MethodInfo> = cf
            .methods
            .iter()
            .filter(|m| m.access_flags.is_native())
            .collect();
        if natives.is_empty() {
            continue;
        }
        out.insert(cf.this_class.clone());
        for sup in resolver.superclass_chain(&cf.this_class) {
            if internal.contains(sup.as_str()) {
                out.insert(sup.clone());
            }
        }
        for m in natives {
            let mut rest = m.descriptor.as_str();
            while let Some(start) = rest.find('L') {
                let Some(end) = rest[start..].find(';') else {
                    break;
                };
                let cls = &rest[start + 1..start + end];
                if internal.contains(cls) {
                    out.insert(cls.to_string());
                }
                rest = &rest[start + end + 1..];
            }
        }
    }
    out
}

/// The `registerJniClass` table of one class: every emitted field and method by JVM name and
/// descriptor, with the parameters kept when the decompiler dropped unused ones, and a decoded
/// field's encoder and decoder, so native code reads and writes its original bits.
fn jni_class_table(
    cf: &ClassFile,
    resolver: &NameResolver,
    dead_fields: &HashSet<StaticFieldKey>,
    inlined_wrappers: &HashSet<MethodKey>,
    dropped_params: &DroppedParamsMap,
    field_encodings: &HashMap<fields::FieldKey, FieldEncoding>,
) -> String {
    let mut fields = Vec::new();
    let mut static_fields = Vec::new();
    for f in &cf.fields {
        let key = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
        if dead_fields.contains(&key) {
            continue;
        }
        let Some(rf) = resolver.fields.get(&key) else {
            continue;
        };
        let prop = quote_ts_string(&rf.ts_name);
        let value = match field_encodings.get(&key) {
            Some(c) => {
                let suffix = if f.descriptor == "J" { "n" } else { "" };
                format!("[{prop}, {}{suffix}, {}{suffix}]", c.encoder, c.decoder)
            }
            None => prop,
        };
        let entry = format!(
            "{}: {value}",
            quote_ts_string(&format!("{}:{}", f.name, f.descriptor))
        );
        if f.access_flags.is_static() {
            static_fields.push(entry);
        } else {
            fields.push(entry);
        }
    }
    let mut methods = Vec::new();
    let mut static_methods = Vec::new();
    for m in &cf.methods {
        if m.name == "<init>" || m.name == "<clinit>" {
            continue;
        }
        let key = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
        if inlined_wrappers.contains(&key) {
            continue;
        }
        let Some(rm) = resolver.methods.get(&key) else {
            continue;
        };
        let name = quote_ts_string(&rm.ts_name);
        let value = match dropped_params.get(&key) {
            Some(dropped) if !dropped.is_empty() => {
                let count = parse_method_descriptor(&m.descriptor)
                    .map(|d| d.params.len())
                    .unwrap_or(0);
                let kept: Vec<String> = (0..count)
                    .filter(|i| !dropped.contains(i))
                    .map(|i| i.to_string())
                    .collect();
                format!("[{name}, [{}]]", kept.join(", "))
            }
            _ => name,
        };
        let entry = format!(
            "{}: {value}",
            quote_ts_string(&format!("{}{}", m.name, m.descriptor))
        );
        if m.access_flags.is_static() {
            static_methods.push(entry);
        } else {
            methods.push(entry);
        }
    }
    let mut groups = Vec::new();
    for (label, entries) in [
        ("fields", fields),
        ("methods", methods),
        ("staticFields", static_fields),
        ("staticMethods", static_methods),
    ] {
        if !entries.is_empty() {
            groups.push(format!("{label}: {{ {} }}", entries.join(", ")));
        }
    }
    format!("{{ {} }}", groups.join(", "))
}

/// Where a member goes in its class: static fields, then the static initializer (after the
/// fields it assigns), static methods, instance fields, constructors, instance methods.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Section {
    StaticField,
    EarlyField,
    StaticInit,
    StaticMethod,
    Field,
    Ctor,
    Method,
}

struct Member {
    section: Section,
    /// order within the section: for fields `readonly` before mutable, then visibility (which a
    /// field's declaration does not show); for methods visibility
    rank: (u8, u8),
    text: String,
    /// a field's initializer, which may need fields declared before it
    init: Option<FieldInit>,
}

struct FieldInit {
    name: (String, String),
    /// fields of the class, of the same kind, the initializer reads
    reads: Vec<(String, String)>,
    /// the initializer may run code, which could read any of them
    runs_code: bool,
}

impl FieldInit {
    fn of(class: &str, name: &str, desc: &str, is_static: bool, init: Option<&IrExpr>) -> Self {
        let mut fi = FieldInit {
            name: (name.to_string(), desc.to_string()),
            reads: Vec::new(),
            runs_code: false,
        };
        if let Some(e) = init {
            fi.scan(class, is_static, e);
        }
        fi
    }

    fn scan(&mut self, class: &str, is_static: bool, e: &IrExpr) {
        match e {
            IrExpr::GetStatic { field, .. } if is_static && field.owner == class => self
                .reads
                .push((field.name.clone(), field.descriptor.clone())),
            IrExpr::GetField {
                receiver, field, ..
            } if !is_static && matches!(receiver.as_ref(), IrExpr::This(_)) => {
                self.reads
                    .push((field.name.clone(), field.descriptor.clone()));
                return;
            }
            // code run for a static can reach the class's statics; for an instance field only
            // an object handed `this` can
            IrExpr::This(_) => self.runs_code = true,
            IrExpr::Invoke { .. }
            | IrExpr::NewObject { .. }
            | IrExpr::NewExternal { .. }
            | IrExpr::Alloc(_)
            | IrExpr::StringConcat(_)
            | IrExpr::PostIncStatic { .. }
            | IrExpr::PostIncField { .. }
                if is_static =>
            {
                self.runs_code = true
            }
            _ => {}
        }
        for c in fields::children(e) {
            self.scan(class, is_static, c);
        }
    }
}

fn access_rank(flags: lazarus_classfile::AccessFlags) -> u8 {
    if flags.is_public() {
        0
    } else if flags.is_protected() {
        1
    } else if flags.is_private() {
        3
    } else {
        2
    }
}

/// Writes a class's members by section and rank. Field initializers run in declaration order,
/// so two whose initializers depend on each other (or run code) keep their relative order.
fn lay_out_members(members: Vec<Member>, out: &mut String) {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let n = members.len();
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg = vec![0usize; n];
    for j in 0..n {
        let Some(bj) = &members[j].init else { continue };
        for i in 0..j {
            let Some(bi) = &members[i].init else { continue };
            if members[i].section == members[j].section
                && (bi.runs_code
                    || bj.runs_code
                    || bj.reads.contains(&bi.name)
                    || bi.reads.contains(&bj.name))
            {
                succ[i].push(j);
                indeg[j] += 1;
            }
        }
    }
    let mut ready: BinaryHeap<Reverse<(Section, (u8, u8), usize)>> = (0..n)
        .filter(|&k| indeg[k] == 0)
        .map(|k| Reverse((members[k].section, members[k].rank, k)))
        .collect();
    let mut prev: Option<(Section, (u8, u8))> = None;
    while let Some(Reverse((section, rank, k))) = ready.pop() {
        for &j in &succ[k] {
            indeg[j] -= 1;
            if indeg[j] == 0 {
                ready.push(Reverse((members[j].section, members[j].rank, j)));
            }
        }
        let text = members[k].text.trim_matches('\n');
        if text.is_empty() {
            continue;
        }
        // the readonly fields sit together, as do the mutable ones; everything else is set apart
        let is_field = matches!(
            section,
            Section::StaticField | Section::EarlyField | Section::Field
        );
        if prev.is_some_and(|p| !(is_field && p.0 == section && p.1.0 == rank.0)) {
            out.push('\n');
        }
        out.push_str(text);
        out.push('\n');
        prev = Some((section, rank));
    }
}

/// Locate the opcode in a mapped config decoder. The packet, opcode and any context parameters
/// can appear in different orders across revisions.
fn config_opcode_parameter(
    ir: &IrMethod,
    mapped_path: &str,
    method: &ResolvedMethod,
    dropped: Option<&BTreeSet<usize>>,
) -> Option<LocalVar> {
    if method.ts_name != "decodeType" || ir.is_static || ir.return_type != ReturnType::Void {
        return None;
    }
    let (package, _) = mapped_path.rsplit_once('/')?;
    if !package
        .split('/')
        .any(|part| matches!(part, "config" | "configdecoder"))
    {
        return None;
    }
    let params = ir
        .params
        .iter()
        .enumerate()
        .filter(|(i, _)| !dropped.is_some_and(|args| args.contains(i)))
        .map(|(_, param)| param);
    if !params
        .clone()
        .any(|p| matches!(p.field_type, FieldType::Object(_)))
    {
        return None;
    }
    let int_slots: Vec<_> = params
        .filter(|p| p.field_type == FieldType::Base(BaseType::Int))
        .map(|p| p.slot)
        .collect();
    let slot = if let [only] = int_slots.as_slice() {
        *only
    } else if let Some(named) = int_slots.iter().find(|&&slot| {
        matches!(
            method.param_names.get(&slot).map(String::as_str),
            Some("opcode" | "code")
        )
    }) {
        *named
    } else if let IrTerminator::Switch {
        expr: IrExpr::Local(var, _),
        ..
    } = &ir.blocks.first()?.terminator
        && int_slots.contains(&var.slot)
    {
        var.slot
    } else {
        return None;
    };
    Some(LocalVar {
        slot,
        bucket: TypeBucket::Int,
    })
}

/// Whether `ir` reads or writes an instance field declared by `class`.
fn uses_instance_fields_of(ir: &IrMethod, class: &str) -> bool {
    let mut found = false;
    let mut look = |e: &IrExpr| {
        if let IrExpr::GetField { field, .. } | IrExpr::PostIncField { field, .. } = e
            && field.owner == class
        {
            found = true;
        }
    };
    for block in &ir.blocks {
        for stmt in &block.stmts {
            if let IrStmt::PutField { field, .. } = stmt
                && field.owner == class
            {
                return true;
            }
            for e in lazarus_ir::temps::stmt_exprs(stmt) {
                lazarus_ir::temps::visit_exprs_pub(e, &mut look);
            }
        }
        lazarus_ir::temps::term_visit_mut(&mut block.terminator.clone(), &mut |e| look(e));
    }
    found
}

#[allow(clippy::too_many_arguments)]
fn emit_class(
    cf: &ClassFile,
    lifted_methods: &[IrMethod],
    resolver: &NameResolver,
    hierarchy: &ClassHierarchy,
    internal_classes: &BTreeSet<String>,
    classes_with_clinit: &BTreeSet<String>,
    native_static_blocks: &BTreeSet<String>,
    after_class: bool,
    interface_inits: &[String],
    deferred_native_inits: &BTreeMap<String, BTreeSet<String>>,
    async_methods: &BTreeSet<(String, String, String)>,
    maybe_async: &MaybeAsync,
    monitor_methods: &BTreeSet<(String, String, String)>,
    wasm_kernels: &WasmKernels,
    non_null_sigs: &NonNullSigs,
    ctor_plans: &HashMap<String, ClassCtorPlan>,
    protected_ctors: &HashSet<&str>,
    dead_fields: &HashSet<StaticFieldKey>,
    inlined_wrappers: &HashSet<MethodKey>,
    dropped_params: &DroppedParamsMap,
    runtime_interfaces: &BTreeSet<String>,
    jni_classes: &BTreeSet<String>,
    reflect_described: &BTreeSet<String>,
    field_encodings: &HashMap<fields::FieldKey, FieldEncoding>,
    reflect_method_names: &BTreeSet<String>,
    finalizer_stand_ins: &BTreeSet<String>,
    described_out: &mut Vec<ClassDescription>,
    jni_out: &mut Vec<ClassDescription>,
    options: &EmitOptions,
    generics: &generics::Generics,
    field_facts: &fields::FieldFacts,
    archive_uses_jogl: bool,
) -> Result<(ImportCollector, String, usize, usize, usize)> {
    let rc = &resolver.classes[&cf.this_class];
    let mut occupied_names: HashSet<String> = resolver
        .classes
        .values()
        .map(|c| c.ts_name.clone())
        .collect();
    // Imports are shared by the whole module. A mapped binding inside any method
    // can shadow both a JDK name such as Integer and its fallback alias LangInteger.
    for (method, ir) in cf.methods.iter().zip(lifted_methods) {
        let key = (
            cf.this_class.clone(),
            method.name.clone(),
            method.descriptor.clone(),
        );
        let mapped = &resolver.methods[&key];
        occupied_names.extend(
            mapped
                .param_names
                .values()
                .chain(mapped.local_names.values())
                .chain(ir.slot_names.values())
                .map(|name| sanitize_member_ident(name)),
        );
    }
    let mut imports = ImportCollector::new(cf.this_class.clone(), occupied_names);
    let mut body = String::new();

    let is_interface = cf.access_flags.is_interface();
    let has_clinit = classes_with_clinit.contains(&cf.this_class);
    let mut init_interfaces = String::new();
    for iface in interface_inits {
        imports.use_jvm_val("initializeClass");
        imports.use_internal_val(iface);
        let _ = writeln!(
            init_interfaces,
            "            initializeClass({});",
            resolver.classes[iface].ts_name
        );
    }

    // Class declaration header
    let prov_prefix = options
        .revision_label
        .as_deref()
        .map(|r| format!("{r} "))
        .unwrap_or_default();
    let _ = writeln!(body, "// {prov_prefix}{}", rc.provenance);

    let kw = if is_interface { "interface" } else { "class" };
    let abs = if !is_interface && cf.access_flags.is_abstract() {
        "abstract "
    } else {
        ""
    };

    let mut header = format!("export {abs}{kw} {}", rc.ts_name);
    // a container: `LinkList<T extends Linkable = Linkable>`
    // (or of anything: `LRUHashCache<T = unknown>`)
    if generics.pairs.contains_key(&cf.this_class) {
        header.push_str("<First = unknown, Second = unknown>");
    } else if let Some(b) = generics.bound.get(&cf.this_class) {
        if b == generics::OBJECT {
            let _ = write!(header, "<T = unknown>");
        } else {
            imports.use_internal_type(b);
            let b_ts = &resolver.classes[b].ts_name;
            let _ = write!(header, "<T extends {b_ts} = {b_ts}>");
        }
    }
    let mut has_ts_super = false;
    if !is_interface {
        if let Some(sup) = &cf.super_class {
            if internal_classes.contains(sup) {
                imports.use_internal_val(sup);
                let sup_ts = generic_parent_type(
                    cf,
                    sup,
                    generics,
                    resolver,
                    internal_classes,
                    &mut imports,
                );
                let _ = write!(header, " extends {sup_ts}");
                has_ts_super = true;
            } else if sup != "java/lang/Object" {
                imports.use_jdk_val(sup);
                let sup_ts = generic_parent_type(
                    cf,
                    sup,
                    generics,
                    resolver,
                    internal_classes,
                    &mut imports,
                );
                let _ = write!(header, " extends {sup_ts}");
                has_ts_super = true;
            }
        }
        if !cf.interfaces.is_empty() {
            let has_any_ctor = cf.methods.iter().any(|m| m.name == "<init>");
            let mut iface_names = Vec::new();
            for iface in &cf.interfaces {
                if internal_classes.contains(iface) {
                    imports.use_internal_type(iface);
                } else if has_any_ctor || cf.access_flags.is_abstract() {
                    imports.use_jdk_type(iface);
                } else {
                    continue;
                }
                iface_names.push(generic_parent_type(
                    cf,
                    iface,
                    generics,
                    resolver,
                    internal_classes,
                    &mut imports,
                ));
            }
            if !iface_names.is_empty() {
                let _ = write!(header, " implements {}", iface_names.join(", "));
            }
        }
    } else if !cf.interfaces.is_empty() {
        let mut iface_names = Vec::new();
        for iface in &cf.interfaces {
            if internal_classes.contains(iface) {
                imports.use_internal_type(iface);
            } else if is_jdk_interface(iface) {
                imports.use_jdk_type(iface);
            } else {
                continue;
            }
            iface_names.push(generic_parent_type(
                cf,
                iface,
                generics,
                resolver,
                internal_classes,
                &mut imports,
            ));
        }
        if !iface_names.is_empty() {
            let _ = write!(header, " extends {}", iface_names.join(", "));
        }
    }
    let _ = writeln!(body, "{header} {{");

    // Mark the runtime-checked interfaces this class implements directly (with their
    // super-interfaces); subclasses inherit the marks through the prototype chain.
    if !is_interface {
        let mut marks: BTreeSet<&str> = BTreeSet::new();
        for iface in &cf.interfaces {
            if runtime_interfaces.contains(iface) {
                marks.insert(iface);
            }
            for anc in resolver.all_ancestors(iface) {
                if let Some(a) = runtime_interfaces.get(&anc) {
                    marks.insert(a);
                }
            }
        }
        if !marks.is_empty() {
            imports.use_jvm_val("markInterfaces");
            let names: Vec<String> = marks.iter().map(|m| format!("'{m}'")).collect();
            let _ = writeln!(
                body,
                "    static {{ markInterfaces(this, {}); }}",
                names.join(", ")
            );
        }
    }

    // Classes reflection can ask about publish their fields and supertypes (Class.describe), in
    // the generated `$reflection.ts` table rather than in the class.
    if !is_interface && reflect_described.contains(&cf.this_class) {
        let binary = |n: &str| quote_ts_string(&n.replace('/', "."));
        let super_name = cf.super_class.as_deref().map_or("null".to_string(), binary);
        let interfaces: Vec<String> = cf.interfaces.iter().map(|i| binary(i)).collect();
        let fields: Vec<String> = cf
            .fields
            .iter()
            .filter(|f| !f.access_flags.is_static())
            .filter(|f| {
                !dead_fields.contains(&(
                    cf.this_class.clone(),
                    f.name.clone(),
                    f.descriptor.clone(),
                ))
            })
            .filter_map(|f| {
                let key = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
                let rf = resolver.fields.get(&key)?;
                let encoding = field_encodings.get(&key).map_or_else(
                    || ", undefined".to_string(),
                    |c| {
                        let suffix = if f.descriptor == "J" { "n" } else { "" };
                        format!(", [{}{suffix}, {}{suffix}]", c.encoder, c.decoder)
                    },
                );
                Some(format!(
                    "[{}, {}, {}{encoding}, {}]",
                    quote_ts_string(&f.name),
                    quote_ts_string(&rf.ts_name),
                    quote_ts_string(&f.descriptor),
                    f.access_flags.0
                ))
            })
            .collect();
        // Constructors reflection can call (Constructor.newInstance), each as its JVM descriptor
        // and a factory over the unboxed arguments, built like a `new` site: the native
        // constructor or the `$new_` factory, without the parameters deobfuscation dropped. An
        // async constructor is left out (newInstance cannot wait), and so is one not emitted.
        let ctor_plan = ctor_plans.get(&cf.this_class);
        let constructors: Vec<String> = if cf.access_flags.is_abstract() {
            Vec::new()
        } else {
            cf.methods
                .iter()
                .filter(|m| m.name == "<init>")
                .filter(|m| {
                    lifted_methods
                        .iter()
                        .any(|lm| lm.method_name == "<init>" && lm.descriptor == m.descriptor)
                })
                .filter_map(|m| {
                    let mkey = (
                        cf.this_class.clone(),
                        "<init>".to_string(),
                        m.descriptor.clone(),
                    );
                    if async_methods.contains(&mkey) {
                        return None;
                    }
                    let count = parse_method_descriptor(&m.descriptor).ok()?.params.len();
                    let dropped = dropped_params.get(&mkey);
                    let unused_defaults = match ctor_plan {
                        Some(ClassCtorPlan::SingleNative {
                            ctor_desc,
                            folded,
                            defaults,
                            ..
                        }) if ctor_desc == &m.descriptor
                            || folded.iter().any(|d| d == &m.descriptor) =>
                        {
                            Some(defaults.as_slice())
                        }
                        _ => None,
                    };
                    let mut kept_pos = 0usize;
                    let mut args: Vec<String> = Vec::new();
                    for i in 0..count {
                        if dropped.is_some_and(|d| d.contains(&i)) {
                            continue;
                        }
                        let is_unused = unused_defaults
                            .and_then(|ds| ds.get(kept_pos))
                            .is_some_and(|d| matches!(d, Some(CtorDefault::Unused)));
                        kept_pos += 1;
                        if !is_unused {
                            args.push(format!("a[{i}] as never"));
                        }
                    }
                    let call = if ctor_plan.is_some_and(|p| p.supports_native_ctor(&m.descriptor)) {
                        format!("new {}({})", rc.ts_name, args.join(", "))
                    } else {
                        let rm =
                            resolver.resolve_method(&cf.this_class, "<init>", &m.descriptor)?;
                        format!(
                            "{}.{}({})",
                            rc.ts_name,
                            ctor_factory_name(&rm.ts_name),
                            args.join(", ")
                        )
                    };
                    let param = if args.is_empty() { "_a" } else { "a" };
                    Some(format!(
                        "[{}, ({param}: unknown[]) => {call}]",
                        quote_ts_string(&m.descriptor)
                    ))
                })
                .collect()
        };
        // Methods reflection looks up by name (Method.invoke), each as its JVM name and descriptor
        // and a call over the unboxed arguments: D3DToolkitFactory reaches `cka.createToolkit` so.
        // An async method's call returns its promise, which the caller of `invoke` awaits (`invoke`
        // counts as blocking); a method not emitted is left out.
        let methods: Vec<String> = cf
            .methods
            .iter()
            .filter(|m| !m.name.starts_with('<') && reflect_method_names.contains(&m.name))
            .filter(|m| {
                lifted_methods
                    .iter()
                    .any(|lm| lm.method_name == m.name && lm.descriptor == m.descriptor)
            })
            .filter_map(|m| {
                let mkey = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
                let rm = resolver.resolve_method(&cf.this_class, &m.name, &m.descriptor)?;
                let count = parse_method_descriptor(&m.descriptor).ok()?.params.len();
                let dropped = dropped_params.get(&mkey);
                let args: Vec<String> = (0..count)
                    .filter(|i| !dropped.is_some_and(|d| d.contains(i)))
                    .map(|i| format!("a[{i}] as never"))
                    .collect();
                let is_static = m.access_flags.is_static();
                let receiver = if is_static {
                    rc.ts_name.clone()
                } else {
                    format!("(t as {})", rc.ts_name)
                };
                let target = if is_static { "_t" } else { "t" };
                let param = if count == 0 { "_a" } else { "a" };
                Some(format!(
                    "[{}, {}, ({target}: unknown, {param}: unknown[]) => {receiver}.{}({}), {}]",
                    quote_ts_string(&m.name),
                    quote_ts_string(&m.descriptor),
                    rm.ts_name,
                    args.join(", "),
                    m.access_flags.0
                ))
            })
            .collect();
        let methods = if methods.is_empty() {
            String::new()
        } else {
            format!(", methods: [{}]", methods.join(", "))
        };
        let enum_flag = if cf.access_flags.has(AccessFlags::ENUM)
            && cf.super_class.as_deref() == Some("java/lang/Enum")
        {
            ", isEnum: true"
        } else {
            ""
        };
        described_out.push(ClassDescription {
            class: cf.this_class.clone(),
            ts_name: rc.ts_name.clone(),
            args: format!(
                "{}, {{ superName: {super_name}, interfaces: [{}], fields: [{}], constructors: [{}]{methods}{enum_flag} }}",
                binary(&cf.this_class),
                interfaces.join(", "),
                fields.join(", "),
                constructors.join(", ")
            ),
            bare_args: Some(format!(
                "{}, {{ superName: {super_name}, interfaces: [{}] }}",
                binary(&cf.this_class),
                interfaces.join(", ")
            )),
        });
    }

    // Classes native code can reach publish their members under JVM names for JNI lookups, in
    // the generated `$jni.ts` table rather than in the class.
    if !is_interface && jni_classes.contains(&cf.this_class) {
        let table = jni_class_table(
            cf,
            resolver,
            dead_fields,
            inlined_wrappers,
            dropped_params,
            field_encodings,
        );
        jni_out.push(ClassDescription {
            class: cf.this_class.clone(),
            ts_name: rc.ts_name.clone(),
            args: format!("{}, {table}", quote_ts_string(&cf.this_class)),
            bare_args: None,
        });
    }

    // Collect fields read/written by a safe synchronous `finalize()V` so they live in a detached
    // `$fin` state bag registered with `FinalizationRegistry` via `ObjectOps.trackFinalizer`.
    // A finalizer that passes `this` to other code needs the full stand-in after collection.
    let can_use_stand_in = finalizer_stand_ins.contains(&cf.this_class);
    let detached = collect_finalizer_fields(cf, lifted_methods, async_methods, can_use_stand_in);
    let fin_stand_in = can_use_stand_in && detached.is_none();
    let mut fin_callback = "finalize";
    let fin_field_keys = if fin_stand_in {
        cf.fields
            .iter()
            .filter(|f| !f.access_flags.is_static())
            .map(|f| (cf.this_class.clone(), f.name.clone(), f.descriptor.clone()))
            .collect()
    } else if !is_interface && let Some((callback, fields)) = detached {
        fin_callback =
            &resolver.methods[&(cf.this_class.clone(), callback.to_owned(), "()V".into())].ts_name;
        fields
    } else {
        BTreeSet::new()
    };

    // Members are gathered here and laid out at the end (`lay_out_members`).
    let mut members: Vec<Member> = Vec::new();

    // Fields (omit dead write-only/unreferenced internal fields)
    let mut fin_type_entries: Vec<String> = Vec::new();
    let mut fin_init_entries: Vec<String> = Vec::new();
    let mut fin_accessors: Vec<String> = Vec::new();
    // TypeScript checks textual initialization order even for a fully constructed instance
    // read from a static block. Declare these instance fields before that block. The jar's
    // `<clinit>` covers what was hoisted out of it; the lifted one also has code that other
    // classes' initialisers sent here.
    let static_reads_instance = cf
        .methods
        .iter()
        .find(|m| m.name == "<clinit>")
        .and_then(|m| m.code.as_ref())
        .is_some_and(|code| {
            code.instructions.iter().any(|insn| {
                matches!(insn.op, lazarus_classfile::Instruction::GetField(idx)
            if cf.constant_pool.field_ref(idx).is_ok_and(|f| f.owner == cf.this_class))
            })
        })
        || lifted_methods
            .iter()
            .find(|m| m.method_name == "<clinit>")
            .is_some_and(|ir| uses_instance_fields_of(ir, &cf.this_class));
    for f in &cf.fields {
        let fkey = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
        if dead_fields.contains(&fkey) {
            continue;
        }
        if fin_field_keys.contains(&fkey) {
            let (ts_name, ts_ty, init, prov) = prepare_field_parts(
                cf,
                f,
                resolver,
                internal_classes,
                non_null_sigs,
                dropped_params,
                &mut imports,
                generics,
            )?;
            // A field proven non-null is assigned by every constructor, but the bag exists
            // before they run and has to start from `null` (typed `never` so it fits).
            let init = if init == "null" && !ts_ty.ends_with("| null") {
                "null!".to_string()
            } else {
                init
            };
            fin_type_entries.push(format!("{ts_name}: {ts_ty}"));
            fin_init_entries.push(format!("{ts_name}: {init}"));
            fin_accessors.push(format!(
                "    // {prov_prefix}{prov}\n    get {ts_name}(): {ts_ty} {{ return this.$fin.{ts_name}; }}\n    set {ts_name}(v: {ts_ty}) {{ this.$fin.{ts_name} = v; }}\n"
            ));
        } else {
            let mut text = String::new();
            emit_field(
                cf,
                f,
                resolver,
                internal_classes,
                non_null_sigs,
                dropped_params,
                &mut imports,
                &mut text,
                &prov_prefix,
                generics,
                field_facts,
            )?;
            let (section, is_static) = if f.access_flags.is_static() {
                (Section::StaticField, true)
            } else {
                (
                    if static_reads_instance {
                        Section::EarlyField
                    } else {
                        Section::Field
                    },
                    false,
                )
            };
            // Native-visible fields retain their layout even when the
            // generated client's only write is in the constructor.
            let mutable =
                jni_classes.contains(&cf.this_class) || !field_facts.readonly.contains(&fkey);
            let init = non_null_sigs.hoisted_field_inits.get(&fkey);
            members.push(Member {
                section,
                rank: (mutable as u8, access_rank(f.access_flags)),
                text,
                init: Some(FieldInit::of(
                    &cf.this_class,
                    &f.name,
                    &f.descriptor,
                    is_static,
                    init,
                )),
            });
        }
    }
    let mut fin_text = String::new();
    if fin_stand_in {
        imports.use_jvm_val("ObjectOps");
        let _ = writeln!(
            fin_text,
            "    private readonly $fin: {{ {} }} = ObjectOps.trackFinalizerStandIn(this, {{ {} }}, {}.prototype);",
            fin_type_entries.join("; "),
            fin_init_entries.join(", "),
            rc.ts_name,
        );
        for acc in &fin_accessors {
            fin_text.push_str(acc);
        }
    } else if !fin_type_entries.is_empty() {
        imports.use_jvm_val("ObjectOps");
        let _ = writeln!(
            fin_text,
            "    private readonly $fin: {{ {} }} = ObjectOps.trackFinalizer(this, {{ {} }}, {}.prototype.{fin_callback});",
            fin_type_entries.join("; "),
            fin_init_entries.join(", "),
            rc.ts_name,
        );
        for acc in &fin_accessors {
            fin_text.push_str(acc);
        }
    }

    if !fin_text.is_empty() {
        members.push(Member {
            section: Section::Field,
            rank: (u8::MAX, 1),
            text: fin_text,
            init: None,
        });
    }

    // Emit class constructor according to `ClassCtorPlan`
    let mut ctor_text = String::new();
    let protected_ctor = protected_ctors.contains(cf.this_class.as_str());
    let ctor_modifier = if protected_ctor { "protected " } else { "" };
    // An implicit TS constructor inherits its parent's visibility. Concrete subclasses
    // of an abstract base must still be constructible by ordinary Java new sites.
    let inherits_ctor_visibility = protected_ctor
        == cf
            .super_class
            .as_deref()
            .is_some_and(|sup| protected_ctors.contains(sup));
    let class_plan = ctor_plans
        .get(&cf.this_class)
        .cloned()
        .unwrap_or(ClassCtorPlan::DefaultEmpty);
    if !is_interface {
        let super_allows_implicit_ctor = !has_ts_super
            || cf.super_class.as_deref().is_some_and(|sup| {
                internal_classes.contains(sup)
                    && ctor_plans.get(sup).is_some_and(|p| match p {
                        ClassCtorPlan::DefaultEmpty | ClassCtorPlan::FactoryOnly => true,
                        ClassCtorPlan::SingleNative { is_zero_arg, .. } => *is_zero_arg,
                        _ => false,
                    })
            });
        match &class_plan {
            ClassCtorPlan::DefaultEmpty | ClassCtorPlan::FactoryOnly => {
                if has_clinit || !super_allows_implicit_ctor || !inherits_ctor_visibility {
                    let _ = writeln!(ctor_text);
                    let _ = writeln!(
                        ctor_text,
                        "    // Allocates the instance for {}.<init>.",
                        cf.this_class
                    );
                    let _ = writeln!(ctor_text, "    {ctor_modifier}constructor() {{");
                    if has_clinit {
                        imports.use_jvm_val("initializeClass");
                        let _ = writeln!(ctor_text, "        initializeClass({});", rc.ts_name);
                    }
                    if has_ts_super {
                        let _ = writeln!(ctor_text, "        super();");
                    }
                    let _ = writeln!(ctor_text, "    }}");
                }
            }
            ClassCtorPlan::SingleNative { .. } => {
                // Emitted directly when `emit_method` processes the single `<init>`.
            }
            ClassCtorPlan::OverloadedNative {
                native_ctors,
                allow_zero_arg,
            } => {
                let _ = writeln!(ctor_text);
                if *allow_zero_arg {
                    let _ = writeln!(
                        ctor_text,
                        "    // Allocates the instance before {}.<init> runs.",
                        cf.this_class
                    );
                    let _ = writeln!(ctor_text, "    {ctor_modifier}constructor();");
                }
                for entry in native_ctors {
                    let mkey = (
                        cf.this_class.clone(),
                        "<init>".to_string(),
                        entry.ctor_desc.clone(),
                    );
                    let nn_set = non_null_sigs.non_null_params.get(&mkey);
                    let mut pdecls = Vec::with_capacity(entry.params.len());
                    for (kept_pos, (orig_idx, ft)) in entry.params.iter().enumerate() {
                        let non_null = nn_set.is_some_and(|s| s.contains(orig_idx));
                        let ty = if non_null {
                            non_null_field_type_to_ts(ft, resolver, internal_classes, &mut imports)
                        } else {
                            field_type_to_ts(ft, resolver, internal_classes, &mut imports)
                        };
                        let ty = ctor_param_generic_ts(
                            ty,
                            &mkey,
                            *orig_idx,
                            non_null,
                            ft,
                            lifted_methods,
                            generics,
                            resolver,
                            internal_classes,
                            &mut imports,
                        );
                        pdecls.push(format!("arg{kept_pos}: {ty}"));
                    }
                    let _ = writeln!(
                        ctor_text,
                        "    // {prov_prefix}{}",
                        resolver.methods[&mkey].provenance
                    );
                    let _ = writeln!(
                        ctor_text,
                        "    {ctor_modifier}constructor({});",
                        pdecls.join(", ")
                    );
                }
                let _ = writeln!(
                    ctor_text,
                    "    // Dispatches to the {}.<init> overloads above.",
                    cf.this_class
                );
                let _ = writeln!(
                    ctor_text,
                    "    {ctor_modifier}constructor(...$args: unknown[]) {{"
                );
                if has_clinit {
                    imports.use_jvm_val("initializeClass");
                    let _ = writeln!(ctor_text, "        initializeClass({});", rc.ts_name);
                }
                if has_ts_super {
                    let _ = writeln!(ctor_text, "        super();");
                }
                for (ei, entry) in native_ctors.iter().enumerate() {
                    let arity = entry.params.len();
                    let same_arity: Vec<&NativeCtorEntry> = native_ctors
                        .iter()
                        .filter(|o| o.ctor_desc != entry.ctor_desc && o.params.len() == arity)
                        .collect();
                    let mut conds = vec![format!("$args.length === {arity}")];
                    if !same_arity.is_empty() {
                        // Pick minimal distinguishing parameter positions by runtime JS `typeof` tag
                        let mut remaining = same_arity;
                        for (pi, (_, ft)) in entry.params.iter().enumerate() {
                            if remaining.is_empty() {
                                break;
                            }
                            let my_tag = ParamRuntimeTag::from_field_type(ft);
                            let distinguishes_some = remaining.iter().any(|o| {
                                ParamRuntimeTag::from_field_type(&o.params[pi].1) != my_tag
                            });
                            if distinguishes_some {
                                conds.push(my_tag.ts_check(&format!("$args[{pi}]")));
                                remaining.retain(|o| {
                                    ParamRuntimeTag::from_field_type(&o.params[pi].1) == my_tag
                                });
                            }
                        }
                    }
                    let mkey = (
                        cf.this_class.clone(),
                        "<init>".to_string(),
                        entry.ctor_desc.clone(),
                    );
                    let nn_set = non_null_sigs.non_null_params.get(&mkey);
                    let mut call_args = Vec::with_capacity(arity);
                    for (pi, (orig_idx, ft)) in entry.params.iter().enumerate() {
                        let non_null = nn_set.is_some_and(|s| s.contains(orig_idx));
                        let ty = if non_null {
                            non_null_field_type_to_ts(ft, resolver, internal_classes, &mut imports)
                        } else {
                            field_type_to_ts(ft, resolver, internal_classes, &mut imports)
                        };
                        let ty = ctor_param_generic_ts(
                            ty,
                            &mkey,
                            *orig_idx,
                            non_null,
                            ft,
                            lifted_methods,
                            generics,
                            resolver,
                            internal_classes,
                            &mut imports,
                        );
                        call_args.push(format!("$args[{pi}] as {ty}"));
                    }
                    let kw = if ei == 0 { "if" } else { "else if" };
                    let _ = writeln!(ctor_text, "        {kw} ({}) {{", conds.join(" && "));
                    let _ = writeln!(
                        ctor_text,
                        "            this.{}({});",
                        entry.init_ts_name,
                        call_args.join(", ")
                    );
                    let _ = writeln!(ctor_text, "        }}");
                }
                let _ = writeln!(ctor_text, "    }}");
            }
        }
    }

    if !ctor_text.is_empty() {
        members.push(Member {
            section: Section::Ctor,
            rank: (0, 0),
            text: ctor_text,
            init: None,
        });
    }

    // Methods
    let mut m_total = 0usize;
    let mut m_struct = 0usize;
    let mut m_disp = 0usize;
    let mut module_init = String::new();

    let deferred_native_owners: Option<Vec<String>> = deferred_native_inits
        .get(&cf.this_class)
        .map(|owners| owners.iter().cloned().collect());
    let has_native_static =
        native_static_blocks.contains(&cf.this_class) || deferred_native_owners.is_some();
    if has_clinit && !cf.methods.iter().any(|m| m.name == "<clinit>") {
        // There is no body in the classfile, but active use must still initialize its parents.
        imports.use_jvm_val("deferClassInitialization");
        let text = if init_interfaces.is_empty() {
            "    static {\n        deferClassInitialization(this);\n    }\n".to_string()
        } else {
            format!(
                "    static {{\n        deferClassInitialization(this, () => {{\n{init_interfaces}        }});\n    }}\n"
            )
        };
        members.push(Member {
            section: Section::StaticInit,
            rank: (0, 0),
            text,
            init: None,
        });
    }
    let folded_ctors: &[String] = match ctor_plans.get(&cf.this_class) {
        Some(ClassCtorPlan::SingleNative { folded, .. }) => folded,
        _ => &[],
    };
    // what the constructor folded into an optional one does: the part both run
    let prune_unread = |body: &mut Vec<StructuredStmt>| {
        assign::prune_unread(body, hierarchy, &cf.this_class, classes_with_clinit);
    };
    let mut optional_shared: Vec<StructuredStmt> = match ctor_plans.get(&cf.this_class) {
        Some(ClassCtorPlan::SingleNative {
            optional: true,
            folded,
            ..
        }) => lifted_methods
            .iter()
            .find(|m| m.method_name == "<init>" && m.descriptor == folded[0])
            .map(structure_method)
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    prune_unread(&mut optional_shared);
    let mut null_prefixes = null_args::find_null_prefixes(cf, lifted_methods, async_methods);
    for prefix in null_prefixes.values_mut() {
        prune_unread(&mut prefix.body);
    }
    for (m, ir) in cf.methods.iter().zip(lifted_methods.iter()) {
        if m.name == "<clinit>" && !has_clinit && !has_native_static {
            continue;
        }
        // folded into the class's constructor, which callers reach with fewer arguments
        if m.name == "<init>" && folded_ctors.contains(&m.descriptor) {
            continue;
        }
        let key = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
        if inlined_wrappers.contains(&key) {
            continue;
        }
        m_total += 1;
        let opcode = config_opcode_parameter(
            ir,
            &rc.mapped_path,
            &resolver.methods[&key],
            dropped_params.get(&key),
        );
        let mut structured =
            lazarus_cfg::structure_method_with_options(ir, opcode, Some(hierarchy));
        if archive_uses_jogl
            && m.name == "run"
            && m.descriptor == "()V"
            && cf.interfaces.iter().any(|i| i == "java/lang/Runnable")
        {
            allow_unsigned_jogl_signlink_natives(&mut structured);
        }
        let is_disp = matches!(structured.as_slice(), [StructuredStmt::Dispatch { .. }]);
        if is_disp {
            m_disp += 1;
        } else {
            m_struct += 1;
        }

        let tracks_fiber = !m.access_flags.is_abstract()
            && m.code.is_some()
            && m.name != "<clinit>"
            && monitor_methods.contains(&(
                cf.this_class.clone(),
                m.name.clone(),
                m.descriptor.clone(),
            ));
        let mut force_wide_null: HashSet<LocalVar> = HashSet::new();
        let array_fills = array_fill::ArrayFills::new(
            ir,
            field_facts,
            non_null_sigs,
            hierarchy,
            classes_with_clinit,
        );
        let safe_accesses = if is_disp {
            bounds::SafeAccesses::default()
        } else {
            // Keep the fields being initialized visible in one-time table-building loops.
            if m.name != "<clinit>" {
                hoist::hoist_loop_invariant_fields(
                    &mut structured,
                    &cf.this_class,
                    classes_with_clinit,
                    m.name == "<init>",
                    &|s| array_fills.recognize(s).is_some(),
                );
            }
            loopopt::optimize_array_loops(
                &mut structured,
                &cf.this_class,
                classes_with_clinit,
                m.name == "<init>",
            );
            prune_unread(&mut structured);
            array_reads::share_array_reads(
                &mut structured,
                &cf.this_class,
                classes_with_clinit,
                hierarchy,
            );
            bounds::find_safe_accesses(
                &structured,
                &cf.this_class,
                classes_with_clinit,
                &field_facts.array_lengths,
            )
        };
        wasm_dump::record_body(&cf.this_class, &m.name, &m.descriptor, &structured);
        let readonly_params = find_readonly_params(ir);
        let prefix = null_prefixes.get(&key);
        let mut bodies = std::iter::once((structured.as_slice(), false))
            .chain(prefix.map(|p| (p.body.as_slice(), true)))
            .peekable();
        while let Some(&(body, specialized)) = bodies.peek() {
            let wide_static_nulls = static_null::widened_writes(
                ir,
                body,
                &safe_accesses,
                &|class| {
                    internal_classes.contains(class)
                        && !generics.bound.contains_key(class)
                        && !generics.pairs.contains_key(class)
                },
                &|field| {
                    let owner = hierarchy.declaring_field_owner(field)?;
                    let key = (
                        owner.to_owned(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    (!non_null_sigs.non_null_fields.contains(&key)).then_some(key)
                },
                &|stmt| array_fills.recognize(stmt).is_some(),
            );
            let mut ctx = MethodEmitCtx {
                cf,
                method: m,
                ir,
                readonly_params: &readonly_params,
                resolver,
                hierarchy,
                internal_classes,
                classes_with_clinit,
                safe_accesses: &safe_accesses,
                array_fills: &array_fills,
                null_prefixes: &null_prefixes,
                async_methods,
                maybe_async,
                wasm_kernels,
                non_null_sigs,
                ctor_plans,
                dropped_params,
                has_ts_super,
                ctor_modifier,
                inherits_ctor_visibility,
                has_native_static,
                module_init: after_class && m.name == "<clinit>",
                init_interfaces: &init_interfaces,
                deferred_native_owners: deferred_native_owners.clone(),
                tracks_fiber,
                conditional_body: maybe_async.conditional_bodies.contains(&key),
                imports: &mut imports,
                prov_prefix: &prov_prefix,
                has_clinit,
                param_var_names: BTreeMap::new(),
                local_var_names: BTreeMap::new(),
                temp_types: BTreeMap::new(),
                non_null: NonNullState::default(),
                scope: scope::Scoping::default(),
                tail_returns: HashSet::new(),
                inline_decl_temps: HashSet::new(),
                declared_inline_temps: HashSet::new(),
                non_null_elem_arrays: HashSet::new(),
                stored_arrays: HashSet::new(),
                used_stack_regs: BTreeSet::new(),
                stack_reg_alias: HashMap::new(),
                ex_reg_read_outside_catches: false,
                native_bool_locals: HashSet::new(),
                address_locals: HashSet::new(),
                runtime_interfaces,
                wide_static_nulls: &wide_static_nulls,
                force_wide_null: force_wide_null.clone(),
                wide_null_needed: HashSet::new(),
                break_narrowed_fields: HashMap::new(),
                generics,
                generic_temps: HashMap::new(),
                optional_shared: &optional_shared,
            };
            let mut method_out = String::new();
            ctx.emit_method(
                body,
                specialized,
                options.revision_label.as_deref(),
                &mut method_out,
            )?;
            let newly: Vec<LocalVar> = ctx
                .wide_null_needed
                .iter()
                .filter(|lv| !force_wide_null.contains(lv))
                .copied()
                .collect();
            if !newly.is_empty() {
                force_wide_null.extend(newly);
                continue;
            }
            let section = if m.name == "<clinit>" {
                Section::StaticInit
            } else if m.name == "<init>" {
                Section::Ctor
            } else if m.access_flags.is_static() {
                Section::StaticMethod
            } else {
                Section::Method
            };
            let rank = if section == Section::Ctor {
                (0, 0)
            } else {
                (access_rank(m.access_flags), 0)
            };
            if ctx.module_init {
                for line in method_out.lines() {
                    let _ = writeln!(module_init, "{}", line.strip_prefix("    ").unwrap_or(line));
                }
            } else {
                members.push(Member {
                    section,
                    rank,
                    text: method_out,
                    init: None,
                });
            }
            bodies.next();
            force_wide_null.clear();
        }
    }

    let static_interface = interface_has_statics(cf);
    if static_interface {
        let (instance, statics) = members
            .into_iter()
            .partition(|m| m.section == Section::Method);
        lay_out_members(instance, &mut body);
        let ts = &rc.ts_name;
        let token = runtime_interfaces.contains(&cf.this_class);
        let _ = writeln!(body, "}}\n");
        // Inside `class {ts} { ... }` the name is the class, not the interface: its instance check
        // names the interface through this alias, so the class passes as the interface's token
        // (`checkCastInterface<{ts}>(value, {ts})`).
        if token {
            let _ = writeln!(body, "type $Interface = {ts};\n");
        }
        let _ = writeln!(body, "export const {ts} = class {ts} {{");
        if token {
            imports.use_jvm_val("interfaceToken");
            let _ = writeln!(
                body,
                "    static readonly interfaceName = '{}';",
                cf.this_class
            );
            let _ = writeln!(
                body,
                "    static readonly [Symbol.hasInstance] = interfaceToken<$Interface>(this.interfaceName)[Symbol.hasInstance];"
            );
        }
        lay_out_members(statics, &mut body);
    } else {
        lay_out_members(members, &mut body);
    }
    let _ = writeln!(body, "}}");
    body.push_str(&module_init);

    if !imports.module_decls.is_empty() {
        let mut prelude = String::new();
        for (name, decl) in &imports.module_decls {
            let _ = writeln!(prelude, "const {name} = {decl};");
        }
        prelude.push('\n');
        body.insert_str(0, &prelude);
    }

    if is_interface && !static_interface && runtime_interfaces.contains(&cf.this_class) {
        imports.use_jvm_val("interfaceToken");
        let _ = writeln!(
            body,
            "\nexport const {ts} = interfaceToken<{ts}>('{}');",
            cf.this_class,
            ts = rc.ts_name
        );
    }

    Ok((imports, body, m_total, m_struct, m_disp))
}

/// Classes whose synchronous `finalize()V` uses `this` itself (`NativeFinalizerQueue.enqueue(this)`,
/// `this.release()`), which a detached field bag alone cannot run. They keep every field in their
/// `$fin` bag, and once an instance is collected a stand-in with its prototype over that bag runs
/// `finalize()` (`ObjectOps.trackFinalizerStandIn`): the stand-in sees the same field values, so a
/// native `dispose` finds its `nativeid` there. Left out when a subclass adds fields the stand-in
/// would lack, or a superclass has a `finalize()V` of its own to run.
fn collect_finalizer_stand_ins(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    async_methods: &BTreeSet<(String, String, String)>,
) -> BTreeSet<String> {
    let by_name: HashMap<&str, &ClassFile> = classes
        .iter()
        .map(|cf| (cf.this_class.as_str(), cf))
        .collect();
    let declares_finalize = |cf: &ClassFile| {
        cf.methods
            .iter()
            .any(|m| !m.access_flags.is_static() && m.name == "finalize" && m.descriptor == "()V")
    };
    let supers = |cf: &ClassFile| -> Vec<&ClassFile> {
        let mut out = Vec::new();
        let mut cur = cf.super_class.as_deref();
        while let Some(name) = cur
            && let Some(sup) = by_name.get(name)
        {
            out.push(*sup);
            cur = sup.super_class.as_deref();
        }
        out
    };
    let mut stand_ins = BTreeSet::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        if cf.access_flags.is_interface() || !declares_finalize(cf) {
            continue;
        }
        let key = (
            cf.this_class.clone(),
            "finalize".to_string(),
            "()V".to_string(),
        );
        if async_methods.contains(&key)
            || collect_finalizer_fields(cf, irs, async_methods, false).is_some()
        {
            continue;
        }
        let Some((_, ir)) = cf.methods.iter().zip(irs.iter()).find(|(m, _)| {
            !m.access_flags.is_static() && m.name == "finalize" && m.descriptor == "()V"
        }) else {
            continue;
        };
        // Nothing but `super.finalize()` (Object's, which does nothing).
        let trivial = ir.blocks.iter().all(|b| {
            matches!(
                b.terminator,
                IrTerminator::Return(None) | IrTerminator::Goto(_)
            ) && b.stmts.iter().all(|s| {
                matches!(s, IrStmt::Expr(IrExpr::Invoke { method, .. })
                        if method.owner == "java/lang/Object" && method.name == "finalize")
            })
        });
        if trivial || supers(cf).iter().any(|s| declares_finalize(s)) {
            continue;
        }
        let subclass_adds_fields = classes.iter().any(|other| {
            other.fields.iter().any(|f| !f.access_flags.is_static())
                && supers(other).iter().any(|s| s.this_class == cf.this_class)
        });
        if !subclass_adds_fields {
            stand_ins.insert(cf.this_class.clone());
        }
    }
    stand_ins
}

/// A Java final class can delegate its entire finalize()V to one of its own cleanup methods.
/// Keep the Java method intact and run that same cleanup on the detached fields after collection.
fn finalizer_delegate<'a>(
    cf: &ClassFile,
    finalize: &IrMethod,
    methods: &'a [IrMethod],
) -> Option<&'a IrMethod> {
    let [block] = finalize.blocks.as_slice() else {
        return None;
    };
    let [
        IrStmt::Expr(IrExpr::Invoke {
            kind: InvokeKind::Virtual | InvokeKind::Special,
            method,
            receiver: Some(receiver),
            args,
            ..
        }),
    ] = block.stmts.as_slice()
    else {
        return None;
    };
    if !cf.access_flags.is_final()
        || !matches!(block.terminator, IrTerminator::Return(None))
        || !block.exception_edges.is_empty()
        || !matches!(receiver.as_ref(), IrExpr::This(_))
        || method.owner != cf.this_class
        || method.descriptor != "()V"
        || !args.is_empty()
    {
        return None;
    }
    cf.methods.iter().zip(methods).find_map(|(m, ir)| {
        (m.name == method.name
            && m.descriptor == method.descriptor
            && m.code.is_some()
            && !m
                .access_flags
                .has(AccessFlags::STATIC | AccessFlags::SUPER_OR_SYNCHRONIZED))
        .then_some(ir)
    })
}

/// Finds the synchronous finalize()V callback and the fields of its receiver it can observe.
/// Keeping only those fields avoids a registry -> unused field -> original object retention cycle.
fn collect_finalizer_fields<'a>(
    cf: &ClassFile,
    lifted_methods: &'a [IrMethod],
    async_methods: &BTreeSet<(String, String, String)>,
    allow_delegate: bool,
) -> Option<(&'a str, BTreeSet<fields::FieldKey>)> {
    let (finalize, ir) = cf
        .methods
        .iter()
        .zip(lifted_methods.iter())
        .find(|(m, _)| {
            !m.access_flags.is_static() && m.name == "finalize" && m.descriptor == "()V"
        })?;
    let mkey = (
        cf.this_class.clone(),
        "finalize".to_string(),
        "()V".to_string(),
    );
    if async_methods.contains(&mkey) {
        return None;
    }
    let ir = if allow_delegate
        && !finalize
            .access_flags
            .has(AccessFlags::SUPER_OR_SYNCHRONIZED)
    {
        finalizer_delegate(cf, ir, lifted_methods).unwrap_or(ir)
    } else {
        ir
    };
    if ir.method_name != "finalize"
        && async_methods.contains(&(
            cf.this_class.clone(),
            ir.method_name.clone(),
            ir.descriptor.clone(),
        ))
    {
        return None;
    }
    let own_instance_fields: BTreeSet<(String, String, String)> = cf
        .fields
        .iter()
        .filter(|f| !f.access_flags.is_static())
        .map(|f| (cf.this_class.clone(), f.name.clone(), f.descriptor.clone()))
        .collect();

    fn walk_cond(
        cond: &IrCondition,
        owner: &str,
        own_fields: &BTreeSet<(String, String, String)>,
        out: &mut BTreeSet<(String, String, String)>,
    ) -> bool {
        match cond {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                walk_expr(lhs, owner, own_fields, out) && walk_expr(rhs, owner, own_fields, out)
            }
            IrCondition::IsNull { expr, .. } => walk_expr(expr, owner, own_fields, out),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                walk_cond(a, owner, own_fields, out) && walk_cond(b, owner, own_fields, out)
            }
        }
    }

    fn walk_expr(
        expr: &IrExpr,
        owner: &str,
        own_fields: &BTreeSet<(String, String, String)>,
        out: &mut BTreeSet<(String, String, String)>,
    ) -> bool {
        match expr {
            IrExpr::This(_) => false,
            IrExpr::Null
            | IrExpr::IntConst(_)
            | IrExpr::LongConst(_)
            | IrExpr::FloatConst(_)
            | IrExpr::DoubleConst(_)
            | IrExpr::StringConst(_)
            | IrExpr::ClassConst(_)
            | IrExpr::Local(_, _)
            | IrExpr::Temp(_, _)
            | IrExpr::StackReg(_, _)
            | IrExpr::GetStatic { .. }
            | IrExpr::Alloc(_)
            | IrExpr::PostIncStatic { .. }
            | IrExpr::PostIncLocal { .. } => true,
            IrExpr::GetField {
                field, receiver, ..
            } => {
                if matches!(receiver.as_ref(), IrExpr::This(_)) {
                    let fkey = (
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    if field.owner == owner && own_fields.contains(&fkey) {
                        out.insert(fkey);
                        true
                    } else {
                        false
                    }
                } else {
                    walk_expr(receiver, owner, own_fields, out)
                }
            }
            IrExpr::PostIncField {
                receiver, field, ..
            } => {
                if matches!(receiver.as_ref(), IrExpr::This(_)) {
                    let fkey = (
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    if field.owner == owner && own_fields.contains(&fkey) {
                        out.insert(fkey);
                        true
                    } else {
                        false
                    }
                } else {
                    walk_expr(receiver, owner, own_fields, out)
                }
            }
            IrExpr::Invoke {
                kind,
                method,
                receiver,
                args,
                ..
            } => {
                if *kind == InvokeKind::Special
                    && method.owner == "java/lang/Object"
                    && method.name == "finalize"
                    && method.descriptor == "()V"
                    && receiver
                        .as_deref()
                        .is_some_and(|r| matches!(r, IrExpr::This(_)))
                    && args.is_empty()
                {
                    return true;
                }
                if let Some(r) = receiver
                    && !walk_expr(r, owner, own_fields, out)
                {
                    return false;
                }
                args.iter().all(|a| walk_expr(a, owner, own_fields, out))
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                walk_expr(lhs, owner, own_fields, out) && walk_expr(rhs, owner, own_fields, out)
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. }
            | IrExpr::NewArray {
                length: operand, ..
            } => walk_expr(operand, owner, own_fields, out),
            IrExpr::ArrayLoad { array, index, .. } => {
                walk_expr(array, owner, own_fields, out) && walk_expr(index, owner, own_fields, out)
            }
            IrExpr::NewExternal { args, .. }
            | IrExpr::NewObject { args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::StringConcat(args) => {
                args.iter().all(|a| walk_expr(a, owner, own_fields, out))
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                walk_cond(cond, owner, own_fields, out)
                    && walk_expr(then_expr, owner, own_fields, out)
                    && walk_expr(else_expr, owner, own_fields, out)
            }
        }
    }

    let mut used_fields = BTreeSet::new();
    for block in &ir.blocks {
        for stmt in &block.stmts {
            let ok = match stmt {
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::PutStatic { value, .. }
                | IrStmt::Expr(value)
                | IrStmt::MonitorEnter(value)
                | IrStmt::MonitorExit(value) => walk_expr(
                    value,
                    &cf.this_class,
                    &own_instance_fields,
                    &mut used_fields,
                ),
                IrStmt::ArrayStore {
                    array,
                    index,
                    value,
                    ..
                } => {
                    walk_expr(
                        array,
                        &cf.this_class,
                        &own_instance_fields,
                        &mut used_fields,
                    ) && walk_expr(
                        index,
                        &cf.this_class,
                        &own_instance_fields,
                        &mut used_fields,
                    ) && walk_expr(
                        value,
                        &cf.this_class,
                        &own_instance_fields,
                        &mut used_fields,
                    )
                }
                IrStmt::PutField {
                    field,
                    receiver,
                    value,
                } => {
                    let recv_ok = if matches!(receiver, IrExpr::This(_)) {
                        let fkey = (
                            field.owner.clone(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        );
                        if field.owner == cf.this_class && own_instance_fields.contains(&fkey) {
                            used_fields.insert(fkey);
                            true
                        } else {
                            false
                        }
                    } else {
                        walk_expr(
                            receiver,
                            &cf.this_class,
                            &own_instance_fields,
                            &mut used_fields,
                        )
                    };
                    recv_ok
                        && walk_expr(
                            value,
                            &cf.this_class,
                            &own_instance_fields,
                            &mut used_fields,
                        )
                }
            };
            if !ok {
                return None;
            }
        }
        let term_ok = match &block.terminator {
            IrTerminator::Goto(_) | IrTerminator::Return(None) | IrTerminator::Unreachable => true,
            IrTerminator::Return(Some(e)) | IrTerminator::Throw(e) => {
                walk_expr(e, &cf.this_class, &own_instance_fields, &mut used_fields)
            }
            IrTerminator::CondBranch { cond, .. } => {
                walk_cond(cond, &cf.this_class, &own_instance_fields, &mut used_fields)
            }
            IrTerminator::Switch { expr, .. } => {
                walk_expr(expr, &cf.this_class, &own_instance_fields, &mut used_fields)
            }
        };
        if !term_ok {
            return None;
        }
    }

    if used_fields.is_empty() {
        None
    } else {
        Some((&ir.method_name, used_fields))
    }
}

#[cfg(test)]
mod finalizer_tests {
    use super::*;

    /// 742 aaj.finalize() delegates to ba(), which queues the two native shader handles on its toolkit.
    #[test]
    fn delegated_cleanup_omits_the_effect_that_owns_the_program() {
        let jar = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/rs2/742/client.jar");
        let mut program = lazarus_classfile::archive::load_archive(jar)
            .unwrap()
            .classes
            .into_iter()
            .find(|cf| cf.this_class == "aaj")
            .unwrap();
        program
            .methods
            .retain(|m| m.name == "finalize" || m.name == "ba");
        let hierarchy = ClassHierarchy::from_classes(std::slice::from_ref(&program));
        let classes = BTreeSet::from([program.this_class.clone()]);
        let methods: Vec<_> = program
            .methods
            .iter()
            .map(|m| lift_method_named(&program, m, &classes, &hierarchy, None).unwrap())
            .collect();
        let synchronous = BTreeSet::new();
        let (callback, fields) =
            collect_finalizer_fields(&program, &methods, &synchronous, true).unwrap();
        assert_eq!(callback, "ba");
        assert_eq!(
            fields
                .into_iter()
                .map(|(_, name, _)| name)
                .collect::<Vec<_>>(),
            ["a", "o", "p"]
        );
        assert!(collect_finalizer_fields(&program, &methods, &synchronous, false).is_none());

        let asynchronous = BTreeSet::from([("aaj".into(), "ba".into(), "()V".into())]);
        assert!(collect_finalizer_fields(&program, &methods, &asynchronous, true).is_none());
        program.access_flags.0 &= !AccessFlags::FINAL;
        assert!(collect_finalizer_fields(&program, &methods, &synchronous, true).is_none());
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_field_parts(
    cf: &ClassFile,
    f: &FieldInfo,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    non_null_sigs: &NonNullSigs,
    dropped_params: &DroppedParamsMap,
    imports: &mut ImportCollector,
    generics: &generics::Generics,
) -> Result<(String, String, String, String)> {
    let fkey = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
    let rf = &resolver.fields[&fkey];
    let ft = parse_field_descriptor(&f.descriptor)?;
    let is_nn_field = non_null_sigs.non_null_fields.contains(&fkey);
    let ts_ty = if is_nn_field {
        non_null_field_type_to_ts(&ft, resolver, internal_classes, imports)
    } else {
        field_type_to_ts(&ft, resolver, internal_classes, imports)
    };
    let init = if let Some(hoisted_expr) = non_null_sigs.hoisted_field_inits.get(&fkey) {
        emit_hoisted_field_init(
            hoisted_expr,
            &ft,
            resolver,
            internal_classes,
            dropped_params,
            imports,
        )
    } else {
        imports.field_constant(f.constant_value.as_ref(), &ft)
    };
    let (ts_ty, init) = field_generic_parts(
        cf,
        f,
        &ft,
        ts_ty,
        init,
        is_nn_field,
        generics,
        resolver,
        internal_classes,
        imports,
    );
    Ok((rf.ts_name.clone(), ts_ty, init, rf.provenance.clone()))
}

#[allow(clippy::too_many_arguments)]
fn emit_field(
    cf: &ClassFile,
    f: &FieldInfo,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    non_null_sigs: &NonNullSigs,
    dropped_params: &DroppedParamsMap,
    imports: &mut ImportCollector,
    out: &mut String,
    prov_prefix: &str,
    generics: &generics::Generics,
    field_facts: &fields::FieldFacts,
) -> Result<()> {
    let fkey = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
    let rf = &resolver.fields[&fkey];
    let ft = parse_field_descriptor(&f.descriptor)?;
    let is_nn_field = non_null_sigs.non_null_fields.contains(&fkey);
    let ts_ty = if is_nn_field {
        non_null_field_type_to_ts(&ft, resolver, internal_classes, imports)
    } else {
        field_type_to_ts(&ft, resolver, internal_classes, imports)
    };
    let static_kw = if f.access_flags.is_static() {
        "static "
    } else {
        ""
    };

    let init = if let Some(hoisted_expr) = non_null_sigs.hoisted_field_inits.get(&fkey) {
        emit_hoisted_field_init(
            hoisted_expr,
            &ft,
            resolver,
            internal_classes,
            dropped_params,
            imports,
        )
    } else {
        imports.field_constant(f.constant_value.as_ref(), &ft)
    };
    let (ts_ty, init) = field_generic_parts(
        cf,
        f,
        &ft,
        ts_ty,
        init,
        is_nn_field,
        generics,
        resolver,
        internal_classes,
        imports,
    );

    let readonly_kw = if field_facts.readonly.contains(&fkey) {
        "readonly "
    } else {
        ""
    };
    let _ = writeln!(out, "    // {prov_prefix}{}", rf.provenance);
    // a field every constructor assigns before anything reads it needs no default
    if (is_nn_field || field_facts.ctor_assigned.contains(&fkey))
        && !non_null_sigs.hoisted_field_inits.contains_key(&fkey)
        && f.constant_value.is_none()
    {
        let _ = writeln!(out, "    {static_kw}{readonly_kw}{}: {ts_ty};", rf.ts_name);
    } else {
        let _ = writeln!(
            out,
            "    {static_kw}{readonly_kw}{}: {ts_ty} = {init};",
            rf.ts_name
        );
    }
    Ok(())
}

/// Render a direct superclass or interface with the element type carried through this edge.
fn generic_parent_type(
    cf: &ClassFile,
    parent: &str,
    generics: &generics::Generics,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    if matches!(parent, COMPARABLE | COMPARATOR) {
        let arg = generics.comparison_arg(&cf.this_class, parent);
        return comparison_type(parent, arg, false, resolver, internal_classes, imports);
    }
    let name = if internal_classes.contains(parent) {
        resolver.classes[parent].ts_name.clone()
    } else if cf.super_class.as_deref() == Some(parent) {
        imports.jdk_value_symbol(parent)
    } else {
        imports.jdk_symbol(parent)
    };
    let arg = generics
        .declared_interface_arg(&cf.this_class, parent)
        .or_else(|| generics.iterator_interface_arg(&cf.this_class, parent));
    generic_ts(
        name,
        &IrType::Ref(parent.to_owned()),
        arg,
        generics,
        resolver,
        internal_classes,
        imports,
    )
}

/// A constructor parameter's type with the type argument of the containers it takes.
#[allow(clippy::too_many_arguments)]
fn ctor_param_generic_ts(
    ts: String,
    ctor: &MethodKey,
    idx: usize,
    non_null: bool,
    ft: &FieldType,
    lifted_methods: &[IrMethod],
    generics: &generics::Generics,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    if generics
        .signature_members
        .variable_params
        .get(ctor)
        .is_some_and(|params| params.contains(&idx))
    {
        return generic_ts(
            ts,
            &IrType::from_field_type(ft),
            Some(&generics::Arg::Var),
            generics,
            resolver,
            internal_classes,
            imports,
        );
    }
    if generics
        .signature_members
        .variable_ctor_params
        .get(ctor)
        .is_some_and(|params| params.contains(&idx))
    {
        return if non_null { "T" } else { "T | null" }.into();
    }
    if generics.pairs.contains_key(&ctor.0) {
        return generics::pair_param_ts(idx, non_null);
    }
    if let FieldType::Object(iface) = ft
        && generics::signatures::parameterized_interface(iface)
        && let Some(arg) = generics
            .signature_members
            .methods
            .get(ctor)
            .and_then(|s| s.params[idx].as_ref())
    {
        return signature_value_type(iface, arg, non_null, resolver, internal_classes, imports);
    }
    let Some(p) = lifted_methods
        .iter()
        .find(|ir| ir.method_name == ctor.1 && ir.descriptor == ctor.2)
        .and_then(|ir| ir.params.get(idx))
    else {
        return ts;
    };
    let lv = LocalVar {
        slot: p.slot,
        bucket: p.ir_type.bucket(),
    };
    let arg = generics.annotation_arg(&generics::Loc::Local(ctor.clone(), lv));
    generic_ts(
        ts,
        &IrType::from_field_type(ft),
        arg,
        generics,
        resolver,
        internal_classes,
        imports,
    )
}

/// A field's type and initializer with the type argument of the containers it holds.
#[allow(clippy::too_many_arguments)]
fn field_generic_parts(
    cf: &ClassFile,
    f: &FieldInfo,
    ft: &FieldType,
    ts_ty: String,
    init: String,
    non_null: bool,
    generics: &generics::Generics,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> (String, String) {
    if !generics.signature_members.variable_fields.is_empty()
        && generics.signature_members.variable_fields.contains(&(
            cf.this_class.clone(),
            f.name.clone(),
            f.descriptor.clone(),
        ))
    {
        return (
            generic_ts(
                ts_ty,
                &IrType::from_field_type(ft),
                Some(&generics::Arg::Var),
                generics,
                resolver,
                internal_classes,
                imports,
            ),
            init,
        );
    }
    if let FieldType::Object(iface) = ft
        && generics::signatures::parameterized_interface(iface)
        && let Some(arg) = f
            .signature
            .as_deref()
            .and_then(generics::signatures::declared_argument)
    {
        return (
            signature_value_type(iface, &arg, non_null, resolver, internal_classes, imports),
            init,
        );
    }
    if generics.is_iterator_array_field(&cf.this_class, &f.name, &f.descriptor) {
        return (
            generics::replace_word(&ts_ty, "unknown", "T | null", true),
            init,
        );
    }
    if let Some(slot) = generics.pair_component(&cf.this_class, &f.name, &f.descriptor) {
        return (generics::pair_param_ts(slot, non_null), init);
    }
    let ty = IrType::from_field_type(ft);
    let arg = generics.field_annotation_arg(&cf.this_class, &f.name, &f.descriptor);
    let ts_ty = generic_ts(
        ts_ty,
        &ty,
        arg,
        generics,
        resolver,
        internal_classes,
        imports,
    );
    let init = generic_ts(
        init,
        &ty,
        arg,
        generics,
        resolver,
        internal_classes,
        imports,
    );
    (ts_ty, init)
}

/// `ts`, rendered for a place holding containers of type `ty`, with their type argument `arg`
/// (`C` becomes `C<A>` wherever it names the type or constructs one).
fn generic_ts(
    ts: String,
    ty: &IrType,
    arg: Option<&generics::Arg>,
    generics: &generics::Generics,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    let (Some(arg), Some(c)) = (arg, generics.container_of(ty)) else {
        return ts;
    };
    let class_ts = if generics::jdk_collection(c).is_some() {
        imports.jdk_symbol(c)
    } else {
        resolver.classes[c].ts_name.clone()
    };
    let Some(arg_ts) = generic_arguments_ts(Some(c), arg, resolver, internal_classes, imports)
    else {
        return ts;
    };
    // A factory declares the generic parameter on the static method, not its owner.
    if let Some(start) = ts.find(&format!("{class_ts}.$new_"))
        && let Some(paren) = ts[start..].find('(')
    {
        let mut ts = ts;
        ts.insert_str(start + paren, &format!("<{arg_ts}>"));
        return ts;
    }
    generics::apply_arg(&ts, &class_ts, &arg_ts)
}

/// Render the arguments of a collection, recursively retaining parameterized keys and values.
fn generic_arguments_ts(
    owner: Option<&str>,
    arg: &generics::Arg,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> Option<String> {
    Some(match arg {
        generics::Arg::Class(_) | generics::Arg::Array(_) => {
            let ts = ir_type_to_ts(&arg.ir_type()?, resolver, internal_classes, imports);
            ts.trim_end_matches(" | null").to_owned()
        }
        generics::Arg::Parameterized { class, arg } => {
            let name = non_null_class_ts(class, resolver, internal_classes, imports);
            let args = generic_arguments_ts(Some(class), arg, resolver, internal_classes, imports)?;
            format!("{name}<{args}>")
        }
        generics::Arg::Map { key, value } => {
            let mut part = |arg: &Option<Box<generics::Arg>>| {
                arg.as_deref()
                    .and_then(|part| {
                        generic_arguments_ts(None, part, resolver, internal_classes, imports)
                    })
                    .unwrap_or_else(|| "unknown".into())
            };
            let known = key.is_some() || value.is_some();
            let parts = known.then(|| format!("{}, {}", part(key), part(value)));
            if owner.is_some_and(generics::map_or_entry) {
                parts?
            } else {
                imports.use_jdk_type(generics::ENTRY);
                let entry = imports.jdk_symbol(generics::ENTRY);
                match parts {
                    Some(parts) => format!("{entry}<{parts}>"),
                    None => entry,
                }
            }
        }
        generics::Arg::Pair { class, parts } => {
            if owner != Some(class.as_str()) {
                return None;
            }
            parts
                .each_ref()
                .map(|part| match part.as_deref() {
                    None => "unknown".to_string(),
                    Some("java/lang/String") => "string".to_string(),
                    Some(x) => {
                        imports.use_internal_type(x);
                        resolver.classes[x].ts_name.clone()
                    }
                })
                .join(", ")
        }
        generics::Arg::Var => "T".to_string(),
    })
}

fn emit_hoisted_field_init(
    expr: &IrExpr,
    ft: &FieldType,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    dropped_params: &DroppedParamsMap,
    imports: &mut ImportCollector,
) -> String {
    match expr {
        IrExpr::Null => "null".to_string(),
        IrExpr::IntConst(v) => imports.int_literal(*v, numeric_literals::int_context(ft)),
        IrExpr::LongConst(v) => imports.long_literal(*v),
        IrExpr::FloatConst(v) => imports.float_literal(*v),
        IrExpr::DoubleConst(v) => imports.double_literal(*v),
        IrExpr::StringConst(s) => quote_ts_string(s),
        IrExpr::NewArray { elem, length } => {
            let int = FieldType::Base(BaseType::Int);
            let len_s = emit_hoisted_field_init(
                length,
                &int,
                resolver,
                internal_classes,
                dropped_params,
                imports,
            );
            emit_new_array_static(elem, &len_s, resolver, internal_classes, imports)
        }
        IrExpr::ArrayInit { elem, elements } => {
            let elem_ft = match (elem, ft) {
                // A Uint8Array represents boolean elements as numbers.
                (ArrayElemType::Boolean, _) => FieldType::Base(BaseType::Int),
                (_, FieldType::Array(inner)) => inner.as_ref().clone(),
                _ => FieldType::Base(array_int_type(elem)),
            };
            let rendered: Vec<String> = elements
                .iter()
                .map(|el| {
                    emit_hoisted_field_init(
                        el,
                        &elem_ft,
                        resolver,
                        internal_classes,
                        dropped_params,
                        imports,
                    )
                })
                .collect();
            emit_array_init_literal(elem, &rendered)
        }
        IrExpr::MultiANewArray { elem, dims } => {
            let int = FieldType::Base(BaseType::Int);
            let mut dim_strs: Vec<String> = dims
                .iter()
                .map(|d| {
                    emit_hoisted_field_init(
                        d,
                        &int,
                        resolver,
                        internal_classes,
                        dropped_params,
                        imports,
                    )
                })
                .collect();
            if dims.len() == 1 {
                let len = dim_strs.remove(0);
                emit_new_array_static(elem, &len, resolver, internal_classes, imports)
            } else {
                imports.use_jvm_val("MultiArrayLeafKind");
                imports.use_jvm_val("newMultiArray");
                let leaf_variant = multi_array_leaf_variant(elem, dims.len());
                let full_ts = array_type_to_ts(elem, resolver, internal_classes, imports);
                let nn_ts = full_ts.strip_suffix(" | null").unwrap_or(&full_ts);
                format!(
                    "newMultiArray<{nn_ts}>([{}], MultiArrayLeafKind.{leaf_variant})",
                    dim_strs.join(", ")
                )
            }
        }
        IrExpr::NewExternal {
            class,
            ctor_desc,
            args,
        } => {
            imports.use_jdk_val(class);
            let sym = imports.jdk_value_symbol(class);
            let param_fts = parse_method_descriptor(ctor_desc)
                .map(|md| md.params)
                .unwrap_or_default();
            let arg_strs: Vec<String> = args
                .iter()
                .enumerate()
                .map(|(idx, a)| {
                    if let Some(pft) = param_fts.get(idx) {
                        emit_hoisted_field_init(
                            a,
                            pft,
                            resolver,
                            internal_classes,
                            dropped_params,
                            imports,
                        )
                    } else {
                        emit_pure_literal_expr(a, imports)
                    }
                })
                .collect();
            format!("new {sym}({})", arg_strs.join(", "))
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            if !internal_classes.contains(class) {
                return emit_hoisted_field_init(
                    &IrExpr::NewExternal {
                        class: class.clone(),
                        ctor_desc: ctor_desc.clone(),
                        args: args.clone(),
                    },
                    ft,
                    resolver,
                    internal_classes,
                    dropped_params,
                    imports,
                );
            }
            imports.use_internal_val(class);
            let ts_cls = &resolver.classes[class].ts_name;
            let param_fts = parse_method_descriptor(ctor_desc)
                .map(|md| md.params)
                .unwrap_or_default();
            let dset =
                dropped_params.get(&(class.clone(), "<init>".to_string(), ctor_desc.clone()));
            let arg_strs: Vec<String> = args
                .iter()
                .enumerate()
                .filter(|(idx, _)| dset.is_none_or(|s| !s.contains(idx)))
                .map(|(idx, a)| {
                    if let Some(pft) = param_fts.get(idx) {
                        emit_hoisted_field_init(
                            a,
                            pft,
                            resolver,
                            internal_classes,
                            dropped_params,
                            imports,
                        )
                    } else {
                        emit_pure_literal_expr(a, imports)
                    }
                })
                .collect();
            format!("new {ts_cls}({})", arg_strs.join(", "))
        }
        IrExpr::Invoke {
            kind: InvokeKind::Static,
            method,
            args,
            ..
        } if internal_classes.contains(&method.owner) => {
            imports.use_internal_val(&method.owner);
            let ts_cls = &resolver.classes[&method.owner].ts_name;
            let rm = resolver.resolve_method(&method.owner, &method.name, &method.descriptor);
            let ts_m = rm
                .map(|r| r.ts_name.as_str())
                .unwrap_or(method.name.as_str());
            let param_fts = parse_method_descriptor(&method.descriptor)
                .map(|md| md.params)
                .unwrap_or_default();
            let dset = dropped_params
                .get(&(
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                ))
                .or_else(|| {
                    rm.and_then(|r| {
                        dropped_params.get(&(
                            r.obf_owner.clone(),
                            r.obf_name.clone(),
                            r.obf_descriptor.clone(),
                        ))
                    })
                });
            let arg_strs: Vec<String> = args
                .iter()
                .enumerate()
                .filter(|(idx, _)| dset.is_none_or(|s| !s.contains(idx)))
                .map(|(idx, a)| {
                    if let Some(pft) = param_fts.get(idx) {
                        emit_hoisted_field_init(
                            a,
                            pft,
                            resolver,
                            internal_classes,
                            dropped_params,
                            imports,
                        )
                    } else {
                        emit_pure_literal_expr(a, imports)
                    }
                })
                .collect();
            format!("{ts_cls}.{ts_m}({})", arg_strs.join(", "))
        }
        IrExpr::Invoke {
            kind: InvokeKind::Static,
            method,
            args,
            ..
        } => {
            imports.use_jdk_val(&method.owner);
            let sym = imports.jdk_value_symbol(&method.owner);
            let param_fts = parse_method_descriptor(&method.descriptor)
                .map(|md| md.params)
                .unwrap_or_default();
            let arg_strs: Vec<String> = args
                .iter()
                .enumerate()
                .map(|(idx, a)| {
                    if let Some(pft) = param_fts.get(idx) {
                        emit_hoisted_field_init(
                            a,
                            pft,
                            resolver,
                            internal_classes,
                            dropped_params,
                            imports,
                        )
                    } else {
                        emit_pure_literal_expr(a, imports)
                    }
                })
                .collect();
            format!("{sym}.{}({})", method.name, arg_strs.join(", "))
        }
        IrExpr::GetStatic { field, .. } if internal_classes.contains(&field.owner) => {
            imports.use_internal_val(&field.owner);
            let ts_cls = &resolver.classes[&field.owner].ts_name;
            let ts_f = resolver
                .resolve_field(&field.owner, &field.name, &field.descriptor)
                .map(|r| r.ts_name.as_str())
                .unwrap_or(field.name.as_str());
            format!("{ts_cls}.{ts_f}")
        }
        _ => default_value_for_field_type(ft).to_string(),
    }
}

fn emit_pure_literal_expr(e: &IrExpr, imports: &mut ImportCollector) -> String {
    match e {
        IrExpr::Null => "null".to_string(),
        IrExpr::IntConst(v) => imports.int_literal(*v, BaseType::Int),
        IrExpr::LongConst(v) => imports.long_literal(*v),
        IrExpr::FloatConst(v) => imports.float_literal(*v),
        IrExpr::DoubleConst(v) => imports.double_literal(*v),
        IrExpr::StringConst(s) => quote_ts_string(s),
        _ => "0".to_string(),
    }
}

fn emit_new_array_static(
    elem: &ArrayElemType,
    len: &str,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    match elem {
        ArrayElemType::Boolean => format!("new Uint8Array({len})"),
        ArrayElemType::Byte => format!("new Int8Array({len})"),
        ArrayElemType::Short => format!("new Int16Array({len})"),
        ArrayElemType::Char => format!("new Uint16Array({len})"),
        ArrayElemType::Int => format!("new Int32Array({len})"),
        ArrayElemType::Long => format!("new BigInt64Array({len})"),
        ArrayElemType::Float => format!("new Float32Array({len})"),
        ArrayElemType::Double => format!("new Float64Array({len})"),
        ArrayElemType::Ref(_) | ArrayElemType::Array(_) => {
            let elem_ts = ir_type_to_ts(&elem.to_ir_type(), resolver, internal_classes, imports);
            format!("new Array<{elem_ts}>({len}).fill(null)")
        }
    }
}

fn array_int_type(elem: &ArrayElemType) -> BaseType {
    match elem {
        ArrayElemType::Byte => BaseType::Byte,
        ArrayElemType::Short => BaseType::Short,
        ArrayElemType::Char => BaseType::Char,
        _ => BaseType::Int,
    }
}

fn emit_array_init_literal(elem: &ArrayElemType, rendered: &[String]) -> String {
    let joined = rendered.join(", ");
    match elem {
        ArrayElemType::Boolean => format!("new Uint8Array([{joined}])"),
        ArrayElemType::Byte => format!("new Int8Array([{joined}])"),
        ArrayElemType::Short => format!("new Int16Array([{joined}])"),
        ArrayElemType::Char => format!("new Uint16Array([{joined}])"),
        ArrayElemType::Int => format!("new Int32Array([{joined}])"),
        ArrayElemType::Long => format!("new BigInt64Array([{joined}])"),
        ArrayElemType::Float => format!("new Float32Array([{joined}])"),
        ArrayElemType::Double => format!("new Float64Array([{joined}])"),
        ArrayElemType::Ref(_) | ArrayElemType::Array(_) => format!("[{joined}]"),
    }
}

#[derive(Clone, Default)]
struct NonNullState {
    locals: HashSet<LocalVar>,
    temps: HashSet<u32>,
    stacks: HashSet<StackReg>,
    this_fields: HashSet<String>,
    /// 2-level narrowed field paths on `this`: `(outer_field_name, inner_field_name)` for `this.a.b !== null`.
    this_nested_fields: HashSet<(String, String)>,
    static_fields: HashSet<(String, String)>,
    /// Integer literals TypeScript's control-flow analysis currently allows for a field.
    narrowed_int_fields: HashMap<(String, String), BTreeSet<i32>>,
    /// Locals currently literal-narrowed to an exact integer constant by an enclosing `=== K` check
    /// or literal assignment in TypeScript CFA.
    narrowed_int_locals: HashMap<LocalVar, BTreeSet<i32>>,
    /// Array locals whose `.length` property TypeScript CFA currently narrows to a set of integer
    /// literals (e.g. from `x !== null && x.length === 10` dispatch chains).
    narrowed_array_lengths: HashMap<LocalVar, BTreeSet<i32>>,
    /// Reference locals TypeScript currently narrows to the literal `null` (last write `x = null`).
    null_locals: HashSet<LocalVar>,
}

impl NonNullState {
    fn clear(&mut self) {
        self.locals.clear();
        self.temps.clear();
        self.stacks.clear();
        self.this_fields.clear();
        self.this_nested_fields.clear();
        self.static_fields.clear();
        self.narrowed_int_fields.clear();
        self.narrowed_int_locals.clear();
        self.narrowed_array_lengths.clear();
        self.null_locals.clear();
    }

    fn intersect(a: &Self, b: &Self) -> Self {
        Self {
            locals: a.locals.intersection(&b.locals).copied().collect(),
            temps: a.temps.intersection(&b.temps).copied().collect(),
            stacks: a.stacks.intersection(&b.stacks).copied().collect(),
            this_fields: a
                .this_fields
                .intersection(&b.this_fields)
                .cloned()
                .collect(),
            this_nested_fields: a
                .this_nested_fields
                .intersection(&b.this_nested_fields)
                .cloned()
                .collect(),
            static_fields: a
                .static_fields
                .intersection(&b.static_fields)
                .cloned()
                .collect(),
            narrowed_int_fields: a
                .narrowed_int_fields
                .iter()
                .filter_map(|(k, v)| {
                    let other = b.narrowed_int_fields.get(k)?;
                    Some((k.clone(), v.union(other).copied().collect()))
                })
                .collect(),
            narrowed_int_locals: a
                .narrowed_int_locals
                .iter()
                .filter_map(|(&k, v)| {
                    let other = b.narrowed_int_locals.get(&k)?;
                    Some((k, v.union(other).copied().collect()))
                })
                .collect(),
            narrowed_array_lengths: a
                .narrowed_array_lengths
                .iter()
                .filter_map(|(&k, v)| {
                    let other = b.narrowed_array_lengths.get(&k)?;
                    Some((k, v.union(other).copied().collect()))
                })
                .collect(),
            null_locals: a
                .null_locals
                .intersection(&b.null_locals)
                .copied()
                .collect(),
        }
    }

    fn intersect_many(states: &[Self], fallback: &Self) -> Self {
        let Some((first, rest)) = states.split_first() else {
            return fallback.clone();
        };
        let mut acc = first.clone();
        for s in rest {
            acc = Self::intersect(&acc, s);
        }
        acc
    }

    fn apply_cond_facts(&mut self, cond: &IrCondition, holds: bool) {
        let mut literals = BTreeSet::new();
        if let Some(field) = compared_int_field(cond, holds, &mut literals) {
            let key = (field.owner.clone(), field.name.clone());
            // When `emit_cond` already widened this comparison (`(f as number) === K`) because
            // `known` excluded `literals`, TypeScript did not narrow `f`; keep `known` intact.
            match self.narrowed_int_fields.get_mut(&key) {
                Some(known) => {
                    if known.iter().any(|v| literals.contains(v)) {
                        known.retain(|v| literals.contains(v));
                    }
                }
                None => {
                    self.narrowed_int_fields.insert(key, literals);
                }
            }
        }
        let mut len_literals = BTreeSet::new();
        if let Some(lv) = compared_array_length(cond, holds, &mut len_literals) {
            match self.narrowed_array_lengths.get_mut(&lv) {
                Some(known) => {
                    if known.iter().any(|v| len_literals.contains(v)) {
                        known.retain(|v| len_literals.contains(v));
                    }
                }
                None => {
                    self.narrowed_array_lengths.insert(lv, len_literals);
                }
            }
        }
        match cond {
            IrCondition::IntCmp { op, lhs, rhs } => {
                let is_eq = (*op == CmpOp::Eq && holds) || (*op == CmpOp::Ne && !holds);
                if is_eq {
                    match (lhs, rhs) {
                        (IrExpr::Local(lv, _), IrExpr::IntConst(v))
                        | (IrExpr::IntConst(v), IrExpr::Local(lv, _)) => {
                            if self
                                .narrowed_int_locals
                                .get(lv)
                                .is_none_or(|known| known.contains(v))
                            {
                                self.narrowed_int_locals.insert(*lv, BTreeSet::from([*v]));
                            }
                        }
                        _ => {}
                    }
                } else if ((*op == CmpOp::Ne && holds) || (*op == CmpOp::Eq && !holds))
                    && let Some((field, v)) =
                        field_and_literal(lhs, rhs).or_else(|| field_and_literal(rhs, lhs))
                    && let Some(known) = self
                        .narrowed_int_fields
                        .get_mut(&(field.owner.clone(), field.name.clone()))
                {
                    // `f !== K` holds: TypeScript drops `K` from the literals it allows `f`.
                    known.remove(&v);
                }
            }
            IrCondition::RefCmp { eq, lhs, rhs }
                if matches!(lhs, IrExpr::Null) || matches!(rhs, IrExpr::Null) =>
            {
                let expr = if matches!(lhs, IrExpr::Null) {
                    rhs
                } else {
                    lhs
                };
                if !matches!(expr, IrExpr::Null) {
                    let synth = IrCondition::IsNull {
                        is_null: *eq,
                        expr: expr.clone(),
                    };
                    self.apply_cond_facts(&synth, holds);
                }
            }
            IrCondition::IsNull { is_null, expr } => {
                // `expr !== null` holds, OR `!(expr === null)` holds
                let proved_non_null = (!*is_null && holds) || (*is_null && !holds);
                if proved_non_null {
                    match expr {
                        IrExpr::Local(lv, _) => {
                            // If `lv` was already in `null_locals`, `emit_cond` widened it to
                            // `(lv as unknown)` so TypeScript still narrows `lv` to `null`.
                            if !self.null_locals.contains(lv) {
                                self.locals.insert(*lv);
                            }
                        }
                        IrExpr::Temp(id, _) => {
                            self.temps.insert(*id);
                        }
                        IrExpr::StackReg(r, _) => {
                            self.stacks.insert(*r);
                        }
                        IrExpr::GetField {
                            receiver, field, ..
                        } if matches!(receiver.as_ref(), IrExpr::This(_)) => {
                            self.this_fields.insert(field.name.clone());
                        }
                        IrExpr::GetField {
                            receiver, field, ..
                        } => {
                            if let IrExpr::GetField {
                                receiver: inner_recv,
                                field: outer_field,
                                ..
                            } = receiver.as_ref()
                                && matches!(inner_recv.as_ref(), IrExpr::This(_))
                            {
                                self.this_nested_fields
                                    .insert((outer_field.name.clone(), field.name.clone()));
                            }
                        }
                        IrExpr::GetStatic { field, .. } => {
                            self.static_fields
                                .insert((field.owner.clone(), field.name.clone()));
                        }
                        _ => {}
                    }
                } else if let IrExpr::Local(lv, _) = expr {
                    // If `lv` was already non-null, `emit_cond` widened it to `(lv as unknown)`.
                    if !self.locals.contains(lv) {
                        self.null_locals.insert(*lv);
                    }
                }
            }
            IrCondition::And(a, b) if holds => {
                self.apply_cond_facts(a, true);
                self.apply_cond_facts(b, true);
            }
            IrCondition::Or(a, b) if !holds => {
                self.apply_cond_facts(a, false);
                self.apply_cond_facts(b, false);
            }
            _ => {}
        }
    }

    fn assigned_int_field(&mut self, field: &MemberRef, value: &IrExpr) {
        let key = (field.owner.clone(), field.name.clone());
        if let IrExpr::IntConst(v) = value {
            self.narrowed_int_fields.insert(key, BTreeSet::from([*v]));
        } else {
            self.narrowed_int_fields.remove(&key);
        }
    }

    fn field_excludes_literal(&self, expr: &IrExpr, constant: &IrExpr) -> bool {
        field_and_literal(expr, constant).is_some_and(|(field, value)| {
            self.narrowed_int_fields
                .get(&(field.owner.clone(), field.name.clone()))
                .is_some_and(|known| !known.contains(&value))
        })
    }

    fn array_length_excludes_literal(&self, expr: &IrExpr, constant: &IrExpr) -> bool {
        array_len_and_literal(expr, constant).is_some_and(|(lv, value)| {
            self.narrowed_array_lengths
                .get(&lv)
                .is_some_and(|known| !known.contains(&value))
        })
    }
}

fn array_len_and_literal(expr: &IrExpr, literal: &IrExpr) -> Option<(LocalVar, i32)> {
    match (expr, literal) {
        (IrExpr::ArrayLength(arr), IrExpr::IntConst(v)) => {
            if let IrExpr::Local(lv, _) = arr.as_ref() {
                Some((*lv, *v))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn compared_array_length(
    cond: &IrCondition,
    holds: bool,
    values: &mut BTreeSet<i32>,
) -> Option<LocalVar> {
    match (holds, cond) {
        (true, IrCondition::Or(a, b)) | (false, IrCondition::And(a, b)) => {
            let mut va = BTreeSet::new();
            let mut vb = BTreeSet::new();
            let la = compared_array_length(a, holds, &mut va)?;
            let lb = compared_array_length(b, holds, &mut vb)?;
            if la == lb {
                values.extend(va);
                values.extend(vb);
                Some(la)
            } else {
                None
            }
        }
        (true, IrCondition::And(a, b)) | (false, IrCondition::Or(a, b)) => {
            let mut va = BTreeSet::new();
            let mut vb = BTreeSet::new();
            let ra = compared_array_length(a, holds, &mut va);
            let rb = compared_array_length(b, holds, &mut vb);
            match (ra, rb) {
                (Some(la), Some(lb)) if la == lb => {
                    let inter: BTreeSet<i32> = va.intersection(&vb).copied().collect();
                    if inter.is_empty() {
                        values.extend(va);
                    } else {
                        values.extend(inter);
                    }
                    Some(la)
                }
                (Some(la), _) => {
                    values.extend(va);
                    Some(la)
                }
                (_, Some(lb)) => {
                    values.extend(vb);
                    Some(lb)
                }
                (None, None) => None,
            }
        }
        (
            true,
            IrCondition::IntCmp {
                op: CmpOp::Eq,
                lhs,
                rhs,
            },
        )
        | (
            false,
            IrCondition::IntCmp {
                op: CmpOp::Ne,
                lhs,
                rhs,
            },
        ) => {
            let (lv, value) =
                array_len_and_literal(lhs, rhs).or_else(|| array_len_and_literal(rhs, lhs))?;
            values.insert(value);
            Some(lv)
        }
        _ => None,
    }
}

fn field_and_literal<'a>(field: &'a IrExpr, literal: &IrExpr) -> Option<(&'a MemberRef, i32)> {
    match (field, literal) {
        (IrExpr::GetField { field, .. } | IrExpr::GetStatic { field, .. }, IrExpr::IntConst(v)) => {
            Some((field, *v))
        }
        _ => None,
    }
}

/// A disjunction of equalities (or a failed conjunction of inequalities) narrows a field
/// to the union of its literals. TypeScript carries that narrowing across calls and awaits.
fn compared_int_field<'a>(
    cond: &'a IrCondition,
    holds: bool,
    values: &mut BTreeSet<i32>,
) -> Option<&'a MemberRef> {
    match (holds, cond) {
        (true, IrCondition::Or(a, b)) | (false, IrCondition::And(a, b)) => {
            let field = compared_int_field(a, holds, values)?;
            (compared_int_field(b, holds, values)? == field).then_some(field)
        }
        // Both sides held (`f === 11 && g.length === 3` inside a disjunction): TypeScript narrows
        // by each, so the field one of them narrows (both: to the common literals).
        (true, IrCondition::And(a, b)) | (false, IrCondition::Or(a, b)) => {
            let mut va = BTreeSet::new();
            let mut vb = BTreeSet::new();
            match (
                compared_int_field(a, holds, &mut va),
                compared_int_field(b, holds, &mut vb),
            ) {
                (Some(fa), Some(fb)) if fa == fb => {
                    values.extend(va.intersection(&vb));
                    Some(fa)
                }
                (Some(fa), _) => {
                    values.extend(va);
                    Some(fa)
                }
                (None, Some(fb)) => {
                    values.extend(vb);
                    Some(fb)
                }
                (None, None) => None,
            }
        }
        (
            true,
            IrCondition::IntCmp {
                op: CmpOp::Eq,
                lhs,
                rhs,
            },
        )
        | (
            false,
            IrCondition::IntCmp {
                op: CmpOp::Ne,
                lhs,
                rhs,
            },
        ) => {
            let (field, value) =
                field_and_literal(lhs, rhs).or_else(|| field_and_literal(rhs, lhs))?;
            values.insert(value);
            Some(field)
        }
        _ => None,
    }
}

struct MethodEmitCtx<'a> {
    cf: &'a ClassFile,
    method: &'a MethodInfo,
    ir: &'a IrMethod,
    resolver: &'a NameResolver,
    hierarchy: &'a ClassHierarchy,
    internal_classes: &'a BTreeSet<String>,
    classes_with_clinit: &'a BTreeSet<String>,
    /// Array accesses that cannot be out of bounds: emitted as plain `a[i]`.
    safe_accesses: &'a bounds::SafeAccesses,
    array_fills: &'a array_fill::ArrayFills<'a>,
    null_prefixes: &'a BTreeMap<MethodKey, null_args::NullPrefix>,
    async_methods: &'a BTreeSet<(String, String, String)>,
    /// How calls into virtual methods with both async and synchronous implementations await.
    maybe_async: &'a MaybeAsync,
    wasm_kernels: &'a WasmKernels,
    non_null_sigs: &'a NonNullSigs,
    ctor_plans: &'a HashMap<String, ClassCtorPlan>,
    dropped_params: &'a DroppedParamsMap,
    has_ts_super: bool,
    ctor_modifier: &'static str,
    inherits_ctor_visibility: bool,
    has_native_static: bool,
    /// This initializer runs in module scope, immediately after the class binding is available.
    module_init: bool,
    init_interfaces: &'a str,
    /// For a static initializer that calls natives: the classes whose natives it calls. It is
    /// emitted as `static { deferNativeInit([...], () => { ... }) }` (see `defer_native_clinits`).
    deferred_native_owners: Option<Vec<String>>,
    tracks_fiber: bool,
    /// Emit the original JVM frame as a generator driven by the first blocking operation.
    conditional_body: bool,
    imports: &'a mut ImportCollector,
    prov_prefix: &'a str,
    has_clinit: bool,
    param_var_names: BTreeMap<LocalVar, String>,
    /// JVM parameter indices for locals that are never reassigned.
    readonly_params: &'a BTreeMap<LocalVar, usize>,
    local_var_names: BTreeMap<LocalVar, String>,
    temp_types: BTreeMap<u32, IrType>,
    non_null: NonNullState,
    /// Non-param locals declared where they are assigned, not at the top of the method.
    scope: scope::Scoping,
    /// The `return;`s left unwritten: see [`returns_at_the_end`].
    tail_returns: HashSet<*const StructuredStmt>,
    /// Single-def temps declared inline at assignment (`const $tN = ...;`).
    inline_decl_temps: HashSet<u32>,
    declared_inline_temps: HashSet<u32>,
    /// Single-def local object arrays unconditionally populated with non-null elements in a `for` loop.
    non_null_elem_arrays: HashSet<LocalVar>,
    /// Locals some array store writes an element into.
    stored_arrays: HashSet<LocalVar>,
    /// Stack registers referenced anywhere in the structured method body.
    used_stack_regs: BTreeSet<StackReg>,
    /// Stack registers read under another name: a catch body's exception register reads as the
    /// `const` bound to the caught exception.
    stack_reg_alias: HashMap<StackReg, String>,
    /// Whether the exception register (`$s0_r`) is read outside every catch body, so a catch
    /// cannot bind the exception to a name of its own.
    ex_reg_read_outside_catches: bool,
    /// Parameters/locals stored natively as TypeScript `boolean` instead of `0 | 1` `number`.
    native_bool_locals: HashSet<LocalVar>,
    /// `long` locals holding only `sun.misc.Unsafe` addresses, stored as `number` (address_locals.rs).
    address_locals: HashSet<LocalVar>,
    /// Internal interfaces with a runtime token (see `collect_runtime_interfaces`).
    runtime_interfaces: &'a BTreeSet<String>,
    /// Reference locals whose `null` writes are emitted as `null as T` (see `wide_null_needed`).
    force_wide_null: HashSet<LocalVar>,
    wide_static_nulls: &'a HashSet<*const IrStmt>,
    /// Locals that were null-tested or dereferenced while TypeScript still narrows them to the
    /// literal `null` from a `x = null` write. In bytecode that is dead code on that path, but
    /// TypeScript would type the non-null side as `never`; the method is emitted again with these
    /// locals in `force_wide_null`.
    wide_null_needed: HashSet<LocalVar>,
    /// Field literal narrowings active at `break $Ln;` statements, merged after `$Ln: ...` ends.
    break_narrowed_fields: HashMap<u32, HashMap<(String, String), BTreeSet<i32>>>,
    /// Generic containers (see `generics`).
    generics: &'a generics::Generics,
    /// Temps of the emitted body the analysis did not see (a hoisted field read), holding
    /// containers with a type argument.
    generic_temps: HashMap<u32, generics::Arg>,
    /// the body of the empty constructor folded into this class's optional one
    optional_shared: &'a [StructuredStmt],
}

impl<'a> MethodEmitCtx<'a> {
    /// The element returned by an erased collection method, including a checked List.set bridge.
    fn collection_result_arg(&self, key: &MethodKey) -> Option<&'a generics::Arg> {
        match (key.1.as_str(), key.2.as_str()) {
            ("next", "()Ljava/lang/Object;") => self
                .generics
                .declared_interface_arg(&key.0, "java/util/Iterator")
                .or_else(|| {
                    self.generics
                        .declared_interface_arg(&key.0, "java/util/ListIterator")
                })
                .or_else(|| self.generics.iterator_next_arg(key)),
            ("previous", "()Ljava/lang/Object;") => self
                .generics
                .declared_interface_arg(&key.0, "java/util/ListIterator")
                .or_else(|| self.generics.iterator_next_arg(key)),
            ("set", "(ILjava/lang/Object;)Ljava/lang/Object;") => {
                self.generics.checked_list_set_return(key)
            }
            _ => None,
        }
    }

    fn method_key(&self) -> (String, String, String) {
        (
            self.cf.this_class.clone(),
            self.method.name.clone(),
            self.method.descriptor.clone(),
        )
    }

    /// The type argument of the containers a place of this method holds.
    fn place_arg(&self, place: &generics::Loc) -> Option<generics::Arg> {
        self.generics
            .annotation_arg(place)
            .cloned()
            .or_else(|| match place {
                generics::Loc::Temp(_, id) => self.generic_temps.get(id).cloned(),
                _ => None,
            })
    }

    /// `ts`, the rendered type of a place, with the type argument of the containers it holds,
    /// or as the class's `T` for a local that only ever holds its `T`.
    fn place_ts(&mut self, place: generics::Loc, ty: &IrType, ts: String) -> String {
        if self.generics.is_var_local(&place) {
            return self.type_param_ts(ts);
        }
        let arg = self.place_arg(&place);
        if arg.is_none()
            && let Some(types) = self.generics.iterator_local_unions.get(&place)
        {
            let element = types
                .iter()
                .map(|ty| {
                    ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports)
                        .trim_end_matches(" | null")
                        .to_owned()
                })
                .collect::<Vec<_>>()
                .join(" | ");
            return generics::apply_arg(
                &ts,
                &self.imports.jdk_symbol("java/util/Iterator"),
                &element,
            );
        }
        generic_ts(
            ts,
            ty,
            arg.as_ref(),
            self.generics,
            self.resolver,
            self.internal_classes,
            self.imports,
        )
    }

    /// `ts` with this container class's node class as its `T`.
    fn type_param_ts(&self, ts: String) -> String {
        match self.generics.bound.get(&self.cf.this_class) {
            // `Object` is `unknown`, which holds `null` too
            Some(b) if b == generics::OBJECT => {
                generics::replace_word(&ts, "unknown", "T | null", true)
            }
            Some(b) => generics::replace_word(&ts, &self.resolver.classes[b].ts_name, "T", true),
            None => ts,
        }
    }

    /// `v`, emitted for a value stored into a place: containers it allocates get the place's
    /// type argument.
    fn place_value(&mut self, place: &generics::Loc, value: &IrExpr, v: String) -> String {
        let arg = self.place_arg(place);
        self.alloc_with_arg(arg.as_ref(), value, v)
    }

    fn alloc_with_arg(&mut self, arg: Option<&generics::Arg>, value: &IrExpr, v: String) -> String {
        if !matches!(
            value,
            IrExpr::NewObject { .. }
                | IrExpr::NewExternal { .. }
                | IrExpr::NewArray { .. }
                | IrExpr::MultiANewArray { .. }
                | IrExpr::ArrayInit { .. }
        ) {
            return v;
        }
        generic_ts(
            v,
            &value.ty(),
            arg,
            self.generics,
            self.resolver,
            self.internal_classes,
            self.imports,
        )
    }

    /// The type argument of the containers an array of containers holds.
    fn elem_store_arg(&self, array: &IrExpr) -> Option<generics::Arg> {
        self.generics
            .expr_arg(&self.method_key(), array, &self.generic_temps)
            .cloned()
    }

    /// The class TypeScript gives what a typed container hands out, when narrower than the
    /// IR's (its type argument, or the bound of the `T` it holds).
    fn generic_elem_type(&self, e: &IrExpr) -> Option<IrType> {
        self.generics
            .narrowed_type(&self.method_key(), e, &self.generic_temps)
    }

    /// `v` (emitted for `e`) as this container's `T`, for a return or a `T` parameter, when
    /// TypeScript does not already type it so.
    fn as_type_param(&self, e: &IrExpr, v: String) -> String {
        if self
            .generics
            .is_var_expr(&self.method_key(), e, &self.generic_temps)
        {
            return v;
        }
        format!("(({v}) as T)")
    }

    fn is_runtime_interface(&self, cls: &str) -> bool {
        self.runtime_interfaces.contains(cls)
    }

    fn note_known_null_use(&mut self, expr: &IrExpr) {
        if let IrExpr::Local(lv, _) = expr
            && self.non_null.null_locals.contains(lv)
        {
            self.wide_null_needed.insert(*lv);
        }
    }

    fn emit_method(
        &mut self,
        structured: &[StructuredStmt],
        null_prefix: bool,
        revision: Option<&str>,
        out: &mut String,
    ) -> Result<()> {
        let rm = &self.resolver.methods[&(
            self.cf.this_class.clone(),
            self.method.name.clone(),
            self.method.descriptor.clone(),
        )];
        let is_static = self.method.access_flags.is_static();
        let is_clinit = self.method.name == "<clinit>";
        let is_init = self.method.name == "<init>";
        // A `native` method has no bytecode but is concrete: without its JNI library loaded the
        // JVM throws `UnsatisfiedLinkError` on call, which is what the emitted body does.
        let is_native = self.method.access_flags.is_native()
            && !self.method.access_flags.is_abstract()
            && self.method.code.is_none();
        let is_abstract =
            self.method.access_flags.is_abstract() || (self.method.code.is_none() && !is_native);

        let mkey = (
            self.cf.this_class.clone(),
            self.method.name.clone(),
            self.method.descriptor.clone(),
        );
        let dropped_for_method = self.dropped_params.get(&mkey);
        let plans = self.ctor_plans;
        let (ctor_defaults, optional_ctor): (&[Option<CtorDefault>], bool) =
            match plans.get(&self.cf.this_class) {
                Some(ClassCtorPlan::SingleNative {
                    ctor_desc,
                    defaults,
                    optional,
                    ..
                }) if is_init && *ctor_desc == self.method.descriptor => (defaults, *optional),
                _ => (&[], false),
            };
        let unused_ctor_params = ctor_defaults
            .iter()
            .filter(|d| matches!(d, Some(CtorDefault::Unused)))
            .count();
        let kept_param_count = (0..self.ir.params.len())
            .filter(|i| dropped_for_method.is_none_or(|s| !s.contains(i)))
            .count()
            - unused_ctor_params;

        // Omit completely empty 0-arg native `constructor() {}` / `constructor() { super(); }`
        // whenever JS/TS's implicit default constructor is semantically and type-wise identical.
        if is_init
            && !is_abstract
            && !self.has_clinit
            && self.inherits_ctor_visibility
            && kept_param_count == 0
            && self
                .ctor_plans
                .get(&self.cf.this_class)
                .is_some_and(|p| p.is_single_native_for(&self.method.descriptor))
        {
            let elide_super = matches!(
                structured.first(),
                Some(StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method,
                    receiver: Some(recv),
                    args,
                    ..
                }))) if method.name == "<init>"
                    && matches!(recv.as_ref(), IrExpr::This(_))
                    && kept_arg_count(method, args, self.dropped_params) == 0
                    && (method.owner == "java/lang/Object"
                        || (self.has_ts_super
                            && (!self.internal_classes.contains(&method.owner)
                                || self
                                    .ctor_plans
                                    .get(&method.owner)
                                    .is_some_and(|p| p.supports_native_ctor(&method.descriptor)))))
            );
            let rem = if elide_super {
                &structured[1..]
            } else {
                structured
            };
            let body_is_empty = rem.is_empty() || matches!(rem, [StructuredStmt::Return(None)]);
            let super_allows_implicit = !self.has_ts_super
                || self.cf.super_class.as_deref().is_some_and(|sup| {
                    self.internal_classes.contains(sup)
                        && self.ctor_plans.get(sup).is_some_and(|p| match p {
                            ClassCtorPlan::DefaultEmpty | ClassCtorPlan::FactoryOnly => true,
                            ClassCtorPlan::SingleNative { is_zero_arg, .. } => *is_zero_arg,
                            _ => false,
                        })
                });
            if body_is_empty && super_allows_implicit {
                return Ok(());
            }
        }

        let _ = writeln!(out);
        let _ = writeln!(out, "    // {}{}", self.prov_prefix, rm.provenance);

        let is_async_sig = !is_clinit
            && self.async_methods.contains(&(
                self.cf.this_class.clone(),
                self.method.name.clone(),
                self.method.descriptor.clone(),
            ));
        let is_async = !is_abstract && is_async_sig;

        // A static method that hides a same-named static of an internal superclass needs
        // `override` under `noImplicitOverride` (TS treats static members as inherited).
        let hides_super_static = is_static
            && !is_clinit
            && self
                .resolver
                .superclass_chain(&self.cf.this_class)
                .iter()
                .any(|sup| {
                    self.resolver.methods.values().any(|other| {
                        other.obf_owner == *sup
                            && other.is_static
                            && other.obf_name != "<clinit>"
                            && other.ts_name == rm.ts_name
                    })
                });

        let mut mods = String::new();
        if is_static {
            mods.push_str("static ");
            if hides_super_static {
                mods.push_str("override ");
            }
        } else {
            if is_abstract && !self.cf.access_flags.is_interface() {
                mods.push_str("abstract ");
            }
            if rm.is_override
                || (rm.ts_name == "toString"
                    && !self.cf.access_flags.is_interface()
                    && self
                        .cf
                        .super_class
                        .as_deref()
                        .is_some_and(|s| s != "java/lang/Object"))
            {
                mods.push_str("override ");
            }
        }
        if is_async && !self.conditional_body {
            mods.push_str("async ");
        }

        let nn_param_indices = self.non_null_sigs.non_null_params.get(&mkey);
        let ret_is_non_null = self.non_null_sigs.non_null_returns.contains(&mkey);
        let signature_args = self.generics.signature_members.methods.get(&mkey);

        // Build parameter list using mapped param names or Fernflower `arg0`, `arg1`, ...
        // skipping any unused dummy parameters proven droppable across the whole JAR.
        let mut param_decls = Vec::with_capacity(self.ir.params.len());
        let mut param_arg_names = Vec::with_capacity(self.ir.params.len());
        let mut param_ts_types = Vec::with_capacity(self.ir.params.len());
        let mut kept_param_arg_names = Vec::with_capacity(self.ir.params.len());
        let mut kept_pos = 0usize;
        for (idx, p) in self.ir.params.iter().enumerate() {
            let arg_name = rm
                .param_names
                .get(&p.slot)
                .map(|s| sanitize_member_ident(s))
                .unwrap_or_else(|| format!("arg{idx}"));
            param_arg_names.push(arg_name.clone());
            if dropped_for_method.is_some_and(|s| s.contains(&idx)) {
                param_ts_types.push(String::new());
                continue;
            }
            let is_nn = nn_param_indices.is_some_and(|set| set.contains(&idx));
            let signature_arg = signature_args.and_then(|s| s.params[idx].as_ref());
            let ts_ty = if !is_static
                && let Some(iface) =
                    comparable::erased_interface(&self.method.name, &self.method.descriptor)
                && let Some(arg) = self.generics.comparison_arg(&self.cf.this_class, iface)
            {
                field_type_to_ts(arg, self.resolver, self.internal_classes, self.imports)
            } else if let Some(arg) = signature_arg
                && let FieldType::Object(iface) = &p.field_type
                && generics::signatures::parameterized_interface(iface)
            {
                signature_value_type(
                    iface,
                    arg,
                    is_nn,
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                )
            } else if is_nn {
                non_null_field_type_to_ts(
                    &p.field_type,
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                )
            } else {
                field_type_to_ts(
                    &p.field_type,
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                )
            };
            let lv = LocalVar {
                slot: p.slot,
                bucket: p.ir_type.bucket(),
            };
            let ts_ty = if self
                .generics
                .signature_members
                .variable_params
                .get(&mkey)
                .is_some_and(|params| params.contains(&idx))
            {
                generic_ts(
                    ts_ty,
                    &p.ir_type,
                    Some(&generics::Arg::Var),
                    self.generics,
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                )
            } else if self
                .generics
                .signature_members
                .variable_ctor_params
                .get(&mkey)
                .is_some_and(|params| params.contains(&idx))
            {
                if is_nn { "T" } else { "T | null" }.to_owned()
            } else if is_init && self.generics.pairs.contains_key(&self.cf.this_class) {
                generics::pair_param_ts(idx, is_nn)
            } else if self.generics.is_elem_param(&mkey, idx)
                || self.generics.is_iterator_array_param(&mkey, idx)
            {
                self.type_param_ts(ts_ty)
            } else {
                self.place_ts(generics::Loc::Local(mkey.clone(), lv), &p.ir_type, ts_ty)
            };
            param_ts_types.push(ts_ty.clone());
            let default = ctor_defaults.get(kept_pos);
            kept_pos += 1;
            match default {
                Some(Some(CtorDefault::Unused)) => continue,
                _ if optional_ctor => param_decls.push(format!("{arg_name}?: {ts_ty}")),
                Some(Some(CtorDefault::Const(e))) => {
                    let d = emit_hoisted_field_init(
                        e,
                        &p.field_type,
                        self.resolver,
                        self.internal_classes,
                        self.dropped_params,
                        self.imports,
                    );
                    param_decls.push(format!("{arg_name}: {ts_ty} = {d}"));
                }
                Some(Some(CtorDefault::Param(i))) => {
                    param_decls.push(format!(
                        "{arg_name}: {ts_ty} = {}",
                        kept_param_arg_names[*i]
                    ));
                }
                _ => param_decls.push(format!("{arg_name}: {ts_ty}")),
            }
            kept_param_arg_names.push(arg_name);
        }

        let base_ret_ts = if let Some(arg) = signature_args.and_then(|s| s.result.as_ref())
            && let ReturnType::Type(FieldType::Object(iface)) = &self.ir.return_type
            && generics::signatures::parameterized_interface(iface)
        {
            signature_value_type(
                iface,
                arg,
                ret_is_non_null,
                self.resolver,
                self.internal_classes,
                self.imports,
            )
        } else if ret_is_non_null {
            match &self.ir.return_type {
                ReturnType::Void => "void".to_string(),
                ReturnType::Type(ft) => non_null_field_type_to_ts(
                    ft,
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                ),
            }
        } else {
            return_type_to_ts(
                &self.ir.return_type,
                self.resolver,
                self.internal_classes,
                self.imports,
            )
        };
        let base_ret_ts = if self
            .generics
            .signature_members
            .variable_results
            .contains(&mkey)
            && let ReturnType::Type(ft) = &self.ir.return_type
        {
            generic_ts(
                base_ret_ts,
                &IrType::from_field_type(ft),
                Some(&generics::Arg::Var),
                self.generics,
                self.resolver,
                self.internal_classes,
                self.imports,
            )
        } else {
            base_ret_ts
        };
        let element_arg = self.collection_result_arg(&mkey);
        let base_ret_ts = if let Some(ty) = element_arg.and_then(generics::Arg::ir_type) {
            let ts = ir_type_to_ts(&ty, self.resolver, self.internal_classes, self.imports);
            if ret_is_non_null {
                ts.trim_end_matches(" | null").to_owned()
            } else {
                ts
            }
        } else if self.generics.queue_element_array_return(&mkey) {
            if ret_is_non_null {
                "Array<T | null>"
            } else {
                "Array<T | null> | null"
            }
            .to_owned()
        } else if element_arg == Some(&generics::Arg::Var) || self.generics.is_elem_return(&mkey) {
            if ret_is_non_null { "T" } else { "T | null" }.to_string()
        } else if let ReturnType::Type(ft) = &self.ir.return_type {
            self.place_ts(
                generics::Loc::Return(mkey.clone()),
                &IrType::from_field_type(ft),
                base_ret_ts,
            )
        } else {
            base_ret_ts
        };
        let value_ret_ts = base_ret_ts.clone();
        let ret_ts = if self.conditional_body {
            format!("{base_ret_ts} | Promise<{base_ret_ts}>")
        } else if is_async_sig {
            format!("Promise<{base_ret_ts}>")
        } else if self.maybe_async.returns.contains(&mkey) {
            // Synchronous, but an override below it is async (maybe-async family).
            format!("{base_ret_ts} | Promise<{base_ret_ts}>")
        } else {
            base_ret_ts
        };

        let class_plan = self.ctor_plans.get(&self.cf.this_class);
        let is_single_native_ctor =
            is_init && class_plan.is_some_and(|p| p.is_single_native_for(&self.method.descriptor));
        let forwards_super_args = is_single_native_ctor
            && matches!(
                structured.first(),
                Some(StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method,
                    receiver: Some(recv),
                    args,
                    ..
                }))) if method.name == "<init>"
                    && self.cf.super_class.as_ref() == Some(&method.owner)
                    && matches!(recv.as_ref(), IrExpr::This(_))
                    && kept_arg_count(method, args, self.dropped_params) != 0
            );
        let needs_static_factory = is_init
            && !self.cf.access_flags.is_abstract()
            && !class_plan.is_some_and(|p| p.supports_native_ctor(&self.method.descriptor));
        let elide_leading_super_init = is_init
            && self.has_ts_super
            && matches!(
                structured.first(),
                Some(StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method,
                    receiver: Some(recv),
                    args,
                    ..
                }))) if method.name == "<init>"
                    && matches!(recv.as_ref(), IrExpr::This(_))
                    && kept_arg_count(method, args, self.dropped_params) == 0
                    && (!self.internal_classes.contains(&method.owner)
                        || self
                            .ctor_plans
                            .get(&method.owner)
                            .is_some_and(|p| p.supports_native_ctor(&method.descriptor)))
            );

        let is_native_static_block = is_clinit && self.has_native_static;
        let overload_guard = jdk_overload_guard(&self.method.name, &self.method.descriptor)
            .filter(|_| !is_static && rm.is_jdk_override && kept_param_arg_names.len() == 2);
        if let Some(guard) = &overload_guard {
            self.imports.use_jdk_type(guard.other_param_class);
            let other = self.imports.jdk_symbol(guard.other_param_class);
            // the override's own parameters are ints (Java's `createImage(int, int)`): typed so,
            // the WasmGC compiler gives the override its Java descriptor
            let int = primitive_ts("int", &mut self.imports);
            param_decls[0] = format!("{}: {other} | {int} | null", kept_param_arg_names[0]);
            param_decls[1] = format!("{}: {int} = 0", kept_param_arg_names[1]);
        }
        let sig = if null_prefix {
            format!(
                "    static #{}WithNull({}): void",
                rm.ts_name,
                param_decls.join(", ")
            )
        } else if is_clinit {
            "    static".to_string()
        } else if is_single_native_ctor {
            format!(
                "    {}constructor({})",
                self.ctor_modifier,
                param_decls.join(", ")
            )
        } else {
            format!(
                "    {mods}{}({}): {ret_ts}",
                rm.ts_name,
                param_decls.join(", ")
            )
        };

        if is_abstract {
            let _ = writeln!(out, "{sig};");
            return Ok(());
        }

        if is_native {
            // Bound through the JNI bridge by `Java_<class>_<name>`; it throws
            // UnsatisfiedLinkError at the call when no loaded library provides the symbol.
            self.imports.use_jni_val("JniMethod");
            let decl = format!(
                "new JniMethod({}, {}, {})",
                quote_ts_string(&self.cf.this_class),
                quote_ts_string(&self.method.name),
                quote_ts_string(&self.method.descriptor)
            );
            let base = format!("$jni_{}", rm.ts_name);
            let mut decl_name = base.clone();
            let mut suffix = 2usize;
            while self
                .imports
                .module_decls
                .get(&decl_name)
                .is_some_and(|d| d != &decl)
            {
                decl_name = format!("{base}_{suffix}");
                suffix += 1;
            }
            self.imports.module_decls.insert(decl_name.clone(), decl);
            let receiver = if is_static {
                self.resolver.classes[&self.cf.this_class].ts_name.clone()
            } else {
                "this".to_string()
            };
            // `call` is the native itself once linked: no argument array per call.
            let call = if kept_param_arg_names.is_empty() {
                format!("{decl_name}.call({receiver})")
            } else {
                format!(
                    "{decl_name}.call({receiver}, {})",
                    kept_param_arg_names.join(", ")
                )
            };
            let _ = writeln!(out, "{sig} {{");
            if matches!(self.ir.return_type, ReturnType::Void) {
                let _ = writeln!(out, "        {call};");
            } else {
                let _ = writeln!(out, "        return {call} as {value_ret_ts};");
            }
            let _ = writeln!(out, "    }}");
            return Ok(());
        }

        let self_ts = &self.resolver.classes[&self.cf.this_class].ts_name;
        if self.module_init {
            let _ = writeln!(out, "    {{");
        } else {
            let _ = writeln!(out, "{sig} {{");
        }
        if let Some(guard) = &overload_guard {
            let first = &kept_param_arg_names[0];
            let _ = writeln!(
                out,
                "        if (typeof {first} !== 'number') {{
            return super.{}({first});
        }}",
                guard.name
            );
        }
        if self.conditional_body {
            self.imports.use_jvm_val("runWithSuspension");
            // Instance bodies live on the prototype. Java clone() and finalizer stand-ins
            // construct receivers without a JS private brand.
            let (modifier, receiver, steps) = if is_static {
                (
                    "static ",
                    self_ts.as_str(),
                    format!("#{}$steps", rm.ts_name),
                )
            } else {
                let mut name = format!("{}$steps", rm.ts_name);
                // A subclass can legally declare a Java method or field ending in "$steps".
                while self.resolver.methods.values().any(|m| m.ts_name == name)
                    || self.resolver.fields.values().any(|f| f.ts_name == name)
                {
                    name.push('$');
                }
                ("private ", "this", name)
            };
            let _ = writeln!(
                out,
                "        return runWithSuspension({receiver}.{steps}({}));",
                kept_param_arg_names.join(", ")
            );
            let _ = writeln!(out, "    }}\n");
            let _ = writeln!(
                out,
                "    // {}{} (resumable body)",
                self.prov_prefix, rm.provenance
            );
            let _ = writeln!(
                out,
                "    {modifier}*{steps}({}): Generator<Promise<unknown>, {value_ret_ts}, unknown> {{",
                param_decls.join(", ")
            );
        }
        let deferred_body_at = if is_clinit && self.has_clinit {
            self.imports.use_jvm_val("deferClassInitialization");
            let _ = writeln!(out, "        deferClassInitialization(this, () => {{");
            out.push_str(self.init_interfaces);
            Some(out.len())
        } else if is_native_static_block && let Some(owners) = self.deferred_native_owners.clone() {
            self.imports.use_jni_val("deferNativeInit");
            let list: Vec<String> = owners.iter().map(|o| quote_ts_string(o)).collect();
            let _ = writeln!(
                out,
                "        deferNativeInit([{}], () => {{",
                list.join(", ")
            );
            Some(out.len())
        } else {
            None
        };

        if self.has_clinit && is_single_native_ctor {
            self.imports.use_jvm_val("initializeClass");
            let _ = writeln!(out, "        initializeClass({self_ts});");
        }
        if is_single_native_ctor && self.has_ts_super && !forwards_super_args {
            let _ = writeln!(out, "        super();");
        }
        let super_at = out.len();

        // If `super()` already ran via TS `constructor()`, strip the leading `super.<init>()` IR stmt
        let structured = if elide_leading_super_init {
            &structured[1..]
        } else {
            structured
        };
        // the body of a constructor whose one parameter is optional runs when it is passed,
        // after what the folded empty constructor also did (before any declaration when that
        // was no more than the superclass constructor)
        let mut guard_at = None;
        let mut guard_stmt = None;
        if is_single_native_ctor && optional_ctor {
            let shared = match self.optional_shared {
                [rest @ .., StructuredStmt::Return(None)] => rest,
                all => all,
            };
            let shared = if elide_leading_super_init {
                shared.get(1..).unwrap_or(&[])
            } else {
                shared
            };
            let common = shared
                .iter()
                .zip(structured)
                .take_while(|(a, b)| a == b)
                .count();
            let is_init_call = |st: &StructuredStmt| {
                matches!(st, StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke { kind: InvokeKind::Special, method, .. }))
                    if method.name == "<init>")
            };
            if structured[..common].iter().all(is_init_call) {
                guard_at = Some(super_at);
            } else {
                guard_stmt = Some(common);
            }
        }

        if let Some(code) = shader_742::sprite_colour_prologue(
            revision,
            self.cf,
            self.method,
            self.resolver,
            &param_arg_names,
        ) {
            out.push_str(&code);
        }

        // Drop-in WASM fast paths, falling back to the method's own body when they decline.
        let kernel = self.wasm_kernels.get(&(
            self.cf.this_class.clone(),
            self.method.name.clone(),
            self.method.descriptor.clone(),
        ));
        match kernel {
            Some(WasmKernel::Bzip2Decompress) if param_arg_names.len() == 5 => {
                self.imports.use_wasm_val("Bzip2Wasm");
                let _ = writeln!(
                    out,
                    "        const $wasmWritten = Bzip2Wasm.decompress({}, {}, {}, {}, {});",
                    param_arg_names[0],
                    param_arg_names[1],
                    param_arg_names[2],
                    param_arg_names[3],
                    param_arg_names[4]
                );
                let _ = writeln!(out, "        if ($wasmWritten >= 0) return $wasmWritten;");
            }
            Some(&WasmKernel::WhirlpoolDigest { offset, length })
                if offset < param_arg_names.len() && length < param_arg_names.len() =>
            {
                self.imports.use_wasm_val("WhirlpoolWasm");
                let _ = writeln!(
                    out,
                    "        const $wasmDigest = WhirlpoolWasm.digest({}, {}, {});",
                    param_arg_names[0], param_arg_names[offset], param_arg_names[length]
                );
                let _ = writeln!(out, "        if ($wasmDigest !== null) return $wasmDigest;");
            }
            _ => {}
        }

        // Assign variable names for parameters and only emit a shadow copy when the parameter's
        // TypeScript type cannot hold every assignment in the method body (e.g. a non-null-narrowed
        // reference param reassigned nullable, or a boolean param overwritten with arbitrary ints).
        let is_dispatch = matches!(structured, [StructuredStmt::Dispatch { .. }]);
        let mut used_local_refs = BTreeMap::new();
        if !is_dispatch {
            count_refs_stmts(
                structured,
                &mut used_local_refs,
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
            );
        }
        let readonly_params = self.readonly_params;
        // Pre-seed readonly boolean parameters so mutable boolean parameters assigned from them
        // also recognize them as native booleans.
        for (idx, p) in self.ir.params.iter().enumerate() {
            if dropped_for_method.is_some_and(|s| s.contains(&idx)) {
                continue;
            }
            let lv = LocalVar {
                slot: p.slot,
                bucket: p.ir_type.bucket(),
            };
            if p.field_type == FieldType::Base(BaseType::Boolean)
                && readonly_params.contains_key(&lv)
            {
                self.native_bool_locals.insert(lv);
            }
        }
        let mut firsts: Vec<(String, IrExpr)> = Vec::new();
        collect_first_assignments(structured, &mut firsts);
        let mut seen = HashSet::new();
        let reassigned: HashSet<_> = firsts
            .iter()
            .filter_map(|(name, _)| (!seen.insert(name)).then_some(name))
            .collect();
        for (tok, value) in &firsts {
            if let Some(id) = tok.strip_prefix("$t").and_then(|n| n.parse::<u32>().ok())
                && !reassigned.contains(tok)
                && self
                    .generics
                    .arg(&generics::Loc::Temp(mkey.clone(), id))
                    .is_none()
                && let Some(a) = self
                    .generics
                    .expr_arg(&mkey, value, &self.generic_temps)
                    .cloned()
            {
                self.generic_temps.insert(id, a);
            }
        }
        let mut next_var_id = 1usize;
        for (idx, p) in self.ir.params.iter().enumerate() {
            if dropped_for_method.is_some_and(|s| s.contains(&idx)) {
                continue;
            }
            let lv = LocalVar {
                slot: p.slot,
                bucket: p.ir_type.bucket(),
            };
            let is_bool = p.field_type == FieldType::Base(BaseType::Boolean);
            let is_nn = nn_param_indices.is_some_and(|set| set.contains(&idx));
            if !is_dispatch && !used_local_refs.contains_key(&lv) {
                self.param_var_names
                    .insert(lv, param_arg_names[idx].clone());
                continue;
            }
            if is_bool {
                if readonly_params.contains_key(&lv)
                    || all_writes_bool_compatible(structured, lv, &self.native_bool_locals)
                {
                    self.param_var_names
                        .insert(lv, param_arg_names[idx].clone());
                    self.native_bool_locals.insert(lv);
                    continue;
                }
            } else {
                let is_readonly = readonly_params.contains_key(&lv);
                let local_ts_ty = ir_type_to_ts(
                    &p.ir_type,
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                );
                let local_ts_ty = self.place_ts(
                    generics::Loc::Local(mkey.clone(), lv),
                    &p.ir_type,
                    local_ts_ty,
                );
                if is_readonly || param_ts_types[idx] == local_ts_ty {
                    self.param_var_names
                        .insert(lv, param_arg_names[idx].clone());
                    if is_nn && is_readonly {
                        self.non_null.locals.insert(lv);
                    }
                    continue;
                }
            }
            // A copy of a mapped parameter keeps its name, made unique with a suffix.
            let vname = if rm.param_names.contains_key(&p.slot) {
                let base = &param_arg_names[idx];
                let mut suffix = 2usize;
                loop {
                    let candidate = format!("{base}_{suffix}");
                    if !param_arg_names.contains(&candidate)
                        && !self.param_var_names.values().any(|n| *n == candidate)
                    {
                        break candidate;
                    }
                    suffix += 1;
                }
            } else {
                let id = next_var_id;
                next_var_id += 1;
                format!("var{id}")
            };
            self.param_var_names.insert(lv, vname.clone());

            let ts_ty = ir_type_to_ts(
                &p.ir_type,
                self.resolver,
                self.internal_classes,
                self.imports,
            );
            let ts_ty = self.place_ts(generics::Loc::Local(mkey.clone(), lv), &p.ir_type, ts_ty);
            let init_expr = if is_bool {
                format!("({} ? 1 : 0)", param_arg_names[idx])
            } else {
                param_arg_names[idx].clone()
            };
            let _ = writeln!(out, "        let {vname}: {ts_ty} = {init_expr};");
            if is_nn {
                self.non_null.locals.insert(lv);
            }
        }

        // Where locals are declared (`const`/`let` at an assignment, `for (let x = ...)`), and
        // inline-declared single-def temps (`const $tN = ...;`), when not using `Dispatch`.
        let param_set: HashSet<LocalVar> = self.param_var_names.keys().copied().collect();
        let params: HashSet<LocalVar> = self
            .ir
            .params
            .iter()
            .map(|p| LocalVar {
                slot: p.slot,
                bucket: p.ir_type.bucket(),
            })
            .collect();
        self.address_locals = address_locals::find(structured, &params);
        // variables some read of which may come before an assignment keep a default value
        let early: Option<HashSet<assign::Var>> =
            (!is_dispatch).then(|| assign::read_unassigned(structured));
        if let Some(early) = &early {
            let candidates: HashSet<LocalVar> = self
                .ir
                .locals
                .keys()
                .filter(|lv| !param_set.contains(lv))
                .copied()
                .collect();
            let unassigned: HashSet<LocalVar> = early
                .iter()
                .filter_map(|v| match v {
                    assign::Var::Local(lv) => Some(*lv),
                    assign::Var::Temp(_) => None,
                })
                .collect();
            self.scope = scope::analyze(structured, &candidates, &unassigned);
            self.tail_returns = HashSet::new();
            returns_at_the_end(structured, &mut self.tail_returns);
            self.inline_decl_temps = find_inline_temps(structured);
            self.stored_arrays = stored_arrays(structured);
            self.non_null_elem_arrays = find_non_null_elem_local_arrays(
                structured,
                self.non_null_sigs,
                &self.non_null.locals,
            );
        }

        // Lifting gives every mapped variable its own slot, but the IR still splits a slot into one
        // `LocalVar` per type bucket, and different slots may carry the same source name. Keep every
        // emitted identifier unique within the method (params, param shadows, locals) so mapped
        // names can never produce duplicate `let`s or silently shadow another variable.
        let mut used_names: HashSet<String> = param_arg_names.iter().cloned().collect();
        used_names.extend(self.param_var_names.values().cloned());
        // Locals holding a `synchronized` block's lock.
        let lock_locals: HashSet<LocalVar> = self
            .ir
            .blocks
            .iter()
            .flat_map(|b| b.stmts.iter())
            .filter_map(|s| match s {
                IrStmt::MonitorEnter(IrExpr::Local(lv, _)) => Some(*lv),
                _ => None,
            })
            .collect();
        for (lv, ty) in &self.ir.locals {
            if !is_dispatch && !used_local_refs.contains_key(lv) {
                continue;
            }
            // a slot split off by an IR pass still holds its origin's variable
            let slot = self
                .ir
                .slot_origins
                .get(&lv.slot)
                .copied()
                .unwrap_or(lv.slot);
            let mapped = self
                .ir
                .slot_names
                .get(&slot)
                .or_else(|| rm.local_names.get(&slot))
                .map(|s| sanitize_member_ident(s));
            let base = match mapped {
                Some(name)
                    if !(lock_locals.contains(lv)
                        && lazarus_ir::temps::is_placeholder_name(&name)) =>
                {
                    name
                }
                _ if lock_locals.contains(lv) => "lock".to_string(),
                _ => {
                    let id = next_var_id;
                    next_var_id += 1;
                    format!("var{id}")
                }
            };
            let mut vname = base.clone();
            let mut suffix = 2usize;
            while used_names.contains(&vname) {
                vname = format!("{base}_{suffix}");
                suffix += 1;
            }
            used_names.insert(vname.clone());
            self.local_var_names.insert(*lv, vname.clone());
            if self.scope.scoped.contains(lv) {
                continue;
            }
            let ts_ty = self.declared_local_ts(*lv, ty);
            let address = self.address_locals.contains(lv);
            if early
                .as_ref()
                .is_some_and(|e| !e.contains(&assign::Var::Local(*lv)))
            {
                let _ = writeln!(out, "        let {vname}: {ts_ty};");
            } else {
                let def = if address {
                    "0"
                } else {
                    default_value_for_ir_type(ty)
                };
                if def == "null" && ts_ty.ends_with(" | null") {
                    if self.force_wide_null.contains(lv) {
                        let _ = writeln!(out, "        let {vname}: {ts_ty} = null as {ts_ty};");
                    } else {
                        let _ = writeln!(out, "        let {vname}: {ts_ty} = null;");
                        self.non_null.null_locals.insert(*lv);
                    }
                } else {
                    let _ = writeln!(out, "        let {vname}: {ts_ty} = {def};");
                }
            }
        }

        // Declare only cross-block stack registers actually read/written in the structured body
        self.ex_reg_read_outside_catches = stack_reg_read_outside_catches(
            structured,
            StackReg {
                slot: 0,
                bucket: TypeBucket::Ref,
            },
        );
        let stack_decls_at = out.len();
        let used_stack_regs = collect_used_stack_regs(structured);
        self.used_stack_regs = used_stack_regs.clone();
        for (&reg, ty) in &self.ir.stack_regs {
            if !used_stack_regs.contains(&reg) {
                continue;
            }
            let rname = stack_reg_name(reg);
            let ts_ty = ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports);
            let ts_ty = self.place_ts(generics::Loc::Stack(mkey.clone(), reg), ty, ts_ty);
            let def = default_value_for_ir_type(ty);
            let _ = writeln!(out, "        let {rname}: {ts_ty} = {def};");
        }

        // Collect all temps assigned in the method and declare non-inline temps at function scope
        let mut all_temps: BTreeMap<u32, IrType> = BTreeMap::new();
        collect_temps_in_stmts(structured, &mut all_temps);
        for (&tid, ty) in &all_temps {
            if self.inline_decl_temps.contains(&tid) {
                continue;
            }
            let ts_ty = ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports);
            let ts_ty = self.place_ts(generics::Loc::Temp(mkey.clone(), tid), ty, ts_ty);
            if early
                .as_ref()
                .is_some_and(|e| !e.contains(&assign::Var::Temp(tid)))
            {
                let _ = writeln!(out, "        let $t{tid}: {ts_ty};");
            } else {
                let def = default_value_for_ir_type(ty);
                let _ = writeln!(out, "        let $t{tid}: {ts_ty} = {def};");
            }
        }
        self.temp_types = all_temps;

        if self.tracks_fiber && !self.conditional_body {
            self.imports.use_jvm_val("ObjectOps");
            let _ = writeln!(out, "        const $fiber = ObjectOps.fiber();");
        }
        // Calls into maybe-async families park their result here to see whether it is a Promise.
        let maybe_await_decl_at = out.len();

        // Emit structured body (omit redundant trailing `return;` on void methods)
        let emit_slice = if self.ir.return_type == ReturnType::Void
            && matches!(structured.last(), Some(StructuredStmt::Return(None)))
        {
            &structured[..structured.len() - 1]
        } else {
            structured
        };
        for (i, st) in emit_slice.iter().enumerate() {
            if guard_stmt == Some(i) {
                guard_at = Some(out.len());
            }
            self.emit_structured_stmt(st, 2, out)?;
        }
        if let Some(code) =
            shader_742::decoder_epilogue(revision, self.cf, self.method, self.resolver)
        {
            out.push_str(&code);
        }

        // Guard TS CFA for non-void methods where structured control flow ends in a loop/branch
        if self.ir.return_type != ReturnType::Void && !definitely_terminates(structured) {
            let _ = writeln!(out, "        throw new Error('Unreachable');");
        }
        if out[maybe_await_decl_at..].contains("($mp = ") {
            out.insert_str(maybe_await_decl_at, "        let $mp: unknown;\n");
        }
        // The suspension runner restores the fiber. Only an explicit monitor or exception handler
        // inside the generated method needs another reference to its owner.
        if self.conditional_body
            && self.tracks_fiber
            && out[maybe_await_decl_at..].contains("$fiber")
        {
            self.imports.use_jvm_val("ObjectOps");
            out.insert_str(
                maybe_await_decl_at,
                "        const $fiber = ObjectOps.fiber();\n",
            );
        }
        drop_unused_stack_decls(out, stack_decls_at);
        self.name_synthetic_variables(structured, out);
        if let Some(at) = guard_at {
            let body: String = out[at..]
                .split_inclusive('\n')
                .map(|l| {
                    if l.trim().is_empty() {
                        l.to_string()
                    } else {
                        format!("    {l}")
                    }
                })
                .collect();
            out.truncate(at);
            let _ = writeln!(
                out,
                "        if ({} !== undefined) {{",
                kept_param_arg_names[0]
            );
            out.push_str(&body);
            let _ = writeln!(out, "        }}");
        }
        if let Some(at) = deferred_body_at {
            let body: String = out[at..]
                .split_inclusive('\n')
                .map(|l| {
                    if l.trim().is_empty() {
                        l.to_string()
                    } else {
                        format!("    {l}")
                    }
                })
                .collect();
            out.truncate(at);
            out.push_str(&body);
            let _ = writeln!(out, "        }});");
        }

        let _ = writeln!(out, "    }}");

        // For non-native constructors (e.g. `async <init>` or ambiguous overloaded classes),
        // emit a clean static factory `static [async] $new_k(...): [Promise<]Self[>]`.
        if needs_static_factory {
            let factory_name = ctor_factory_name(&rm.ts_name);
            let async_kw = if is_async { "async " } else { "" };
            let await_kw = if is_async { "await " } else { "" };
            // a container's factory has its own `T` (static members cannot use the class's)
            let (type_params, self_ty) = match self.generics.bound.get(&self.cf.this_class) {
                Some(b) if b == generics::OBJECT => {
                    ("<T = unknown>".to_string(), format!("{self_ts}<T>"))
                }
                Some(b) => {
                    let b_ts = &self.resolver.classes[b].ts_name;
                    (
                        format!("<T extends {b_ts} = {b_ts}>"),
                        format!("{self_ts}<T>"),
                    )
                }
                None if self.generics.pairs.contains_key(&self.cf.this_class) => (
                    "<First = unknown, Second = unknown>".to_string(),
                    format!("{self_ts}<First, Second>"),
                ),
                None => (String::new(), self_ts.clone()),
            };
            let factory_ret = if is_async {
                format!("Promise<{self_ty}>")
            } else {
                self_ty.clone()
            };
            let _ = writeln!(out);
            let _ = writeln!(out, "    // {}{}", self.prov_prefix, rm.provenance);
            let _ = writeln!(
                out,
                "    static {async_kw}{factory_name}{type_params}({}): {factory_ret} {{",
                param_decls.join(", ")
            );
            let _ = writeln!(out, "        const $self = new {self_ty}();");
            let _ = writeln!(
                out,
                "        {await_kw}$self.{}({});",
                rm.ts_name,
                kept_param_arg_names.join(", ")
            );
            let _ = writeln!(out, "        return $self;");
            let _ = writeln!(out, "    }}");
        }
        Ok(())
    }

    /// The type a local is declared with when its declaration does not assign it.
    fn declared_local_ts(&mut self, lv: LocalVar, ty: &IrType) -> String {
        if self.address_locals.contains(&lv) {
            return "number".to_string();
        }
        let ts_ty = if self.non_null_elem_arrays.contains(&lv)
            && let IrType::Array(elem) = ty
            && let ArrayElemType::Ref(cls) = elem.as_ref()
        {
            let elem_nn =
                non_null_class_ts(cls, self.resolver, self.internal_classes, self.imports);
            format!("Array<{elem_nn}> | null")
        } else {
            ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports)
        };
        self.place_ts(generics::Loc::Local(self.method_key(), lv), ty, ts_ty)
    }

    fn emit_structured_stmt(
        &mut self,
        st: &StructuredStmt,
        indent: usize,
        out: &mut String,
    ) -> Result<()> {
        if self.tail_returns.contains(&(st as *const _)) {
            return Ok(());
        }
        let pad = "    ".repeat(indent);
        // locals assigned on every path through this statement before any later use reads them
        for lv in self.scope.bare_before(st).to_vec() {
            let ty = self.ir.locals[&lv].clone();
            let ts_ty = self.declared_local_ts(lv, &ty);
            let _ = writeln!(out, "{pad}let {}: {ts_ty};", self.local_name(lv));
        }
        match st {
            StructuredStmt::Ir(ir_st) => self.emit_ir_stmt(ir_st, indent, out),
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let c = self.emit_cond(cond)?;
                let before = self.non_null.clone();
                let _ = writeln!(out, "{pad}if ({c}) {{");
                self.non_null = before.clone();
                self.non_null.apply_cond_facts(cond, true);
                for s in then_body {
                    self.emit_structured_stmt(s, indent + 1, out)?;
                }
                let then_after = self.non_null.clone();
                if else_body.is_empty() {
                    let _ = writeln!(out, "{pad}}}");
                    let mut fallthrough = before;
                    fallthrough.apply_cond_facts(cond, false);
                    if definitely_terminates(then_body) {
                        self.non_null = fallthrough;
                    } else {
                        self.non_null = NonNullState::intersect(&then_after, &fallthrough);
                    }
                } else if let [
                    StructuredStmt::If {
                        cond: else_cond,
                        then_body: else_then,
                        else_body: else_else,
                    },
                ] = else_body.as_slice()
                {
                    // Emit flat `else if (...)` chain instead of deeply nested `else { if (...) }`
                    let mut surviving: Vec<NonNullState> = Vec::new();
                    if !definitely_terminates(then_body) {
                        surviving.push(then_after);
                    }
                    let mut chain_base = before.clone();
                    chain_base.apply_cond_facts(cond, false);
                    let mut cur_cond = else_cond;
                    let mut cur_then = else_then;
                    let mut cur_else = else_else;
                    loop {
                        self.non_null = chain_base.clone();
                        let ec = self.emit_cond(cur_cond)?;
                        let _ = writeln!(out, "{pad}}} else if ({ec}) {{");
                        self.non_null = chain_base.clone();
                        self.non_null.apply_cond_facts(cur_cond, true);
                        for s in cur_then {
                            self.emit_structured_stmt(s, indent + 1, out)?;
                        }
                        if !definitely_terminates(cur_then) {
                            surviving.push(self.non_null.clone());
                        }
                        chain_base.apply_cond_facts(cur_cond, false);
                        if cur_else.is_empty() {
                            surviving.push(chain_base.clone());
                            let _ = writeln!(out, "{pad}}}");
                            break;
                        } else if let [
                            StructuredStmt::If {
                                cond: nc,
                                then_body: nt,
                                else_body: ne,
                            },
                        ] = cur_else.as_slice()
                        {
                            cur_cond = nc;
                            cur_then = nt;
                            cur_else = ne;
                        } else {
                            let _ = writeln!(out, "{pad}}} else {{");
                            self.non_null = chain_base.clone();
                            for s in cur_else {
                                self.emit_structured_stmt(s, indent + 1, out)?;
                            }
                            if !definitely_terminates(cur_else) {
                                surviving.push(self.non_null.clone());
                            }
                            let _ = writeln!(out, "{pad}}}");
                            break;
                        }
                    }
                    self.non_null = NonNullState::intersect_many(&surviving, &before);
                } else {
                    let _ = writeln!(out, "{pad}}} else {{");
                    self.non_null = before.clone();
                    self.non_null.apply_cond_facts(cond, false);
                    for s in else_body {
                        self.emit_structured_stmt(s, indent + 1, out)?;
                    }
                    let else_after = self.non_null.clone();
                    let _ = writeln!(out, "{pad}}}");
                    let mut surviving = Vec::new();
                    if !definitely_terminates(then_body) {
                        surviving.push(then_after);
                    }
                    if !definitely_terminates(else_body) {
                        surviving.push(else_after);
                    }
                    self.non_null = NonNullState::intersect_many(&surviving, &before);
                }
                Ok(())
            }
            StructuredStmt::While { cond, body } => {
                invalidate_non_null_in_stmts(body, &mut self.non_null);
                let before = self.non_null.clone();
                let c = self.emit_cond(cond)?;
                let _ = writeln!(out, "{pad}while ({c}) {{");
                self.non_null = before.clone();
                self.non_null.apply_cond_facts(cond, true);
                for s in body {
                    self.emit_structured_stmt(s, indent + 1, out)?;
                }
                let _ = writeln!(out, "{pad}}}");
                self.non_null = before;
                if !has_break_at_depth0(body) {
                    self.non_null.apply_cond_facts(cond, false);
                }
                Ok(())
            }
            StructuredStmt::For { .. } => self.emit_for_stmt(st, &[], indent, out),
            StructuredStmt::DoWhile { body, cond } => {
                invalidate_non_null_in_stmts(body, &mut self.non_null);
                let before = self.non_null.clone();
                let _ = writeln!(out, "{pad}do {{");
                self.non_null = before.clone();
                for s in body {
                    self.emit_structured_stmt(s, indent + 1, out)?;
                }
                self.non_null = before.clone();
                let c = self.emit_cond(cond)?;
                let _ = writeln!(out, "{pad}}} while ({c});");
                self.non_null = before;
                if !has_break_at_depth0(body) {
                    self.non_null.apply_cond_facts(cond, false);
                }
                Ok(())
            }
            StructuredStmt::Loop { body } => {
                invalidate_non_null_in_stmts(body, &mut self.non_null);
                let before = self.non_null.clone();
                let _ = writeln!(out, "{pad}while (true) {{");
                self.non_null = before.clone();
                for s in body {
                    self.emit_structured_stmt(s, indent + 1, out)?;
                }
                let _ = writeln!(out, "{pad}}}");
                self.non_null = before;
                Ok(())
            }
            StructuredStmt::Block(body) => {
                let before = self.non_null.clone();
                let _ = writeln!(out, "{pad}{{");
                for s in body {
                    self.emit_structured_stmt(s, indent + 1, out)?;
                }
                let _ = writeln!(out, "{pad}}}");
                self.non_null = before;
                invalidate_non_null_in_stmts(body, &mut self.non_null);
                Ok(())
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                let before = self.non_null.clone();
                let res = self.emit_try_catch(try_body, catches, indent, out);
                let mut preserved = before;
                invalidate_non_null_in_stmts(try_body, &mut preserved);
                for c in catches {
                    invalidate_non_null_in_stmts(&c.body, &mut preserved);
                }
                self.non_null.clear();
                self.non_null.null_locals = preserved.null_locals;
                self.non_null.narrowed_int_fields = preserved.narrowed_int_fields;
                self.non_null.narrowed_int_locals = preserved.narrowed_int_locals;
                self.non_null.narrowed_array_lengths = preserved.narrowed_array_lengths;
                res
            }
            StructuredStmt::Switch {
                expr,
                cases,
                default,
            } => {
                let e = self.emit_expr(expr)?;
                let key_type = self.comparison_int_type(expr);
                let before = self.non_null.clone();
                let _ = writeln!(out, "{pad}switch ({e}) {{");
                for (keys, body) in cases {
                    for k in keys {
                        let k = self.imports.int_literal(*k, key_type);
                        let _ = writeln!(out, "{pad}    case {k}:");
                    }
                    let _ = writeln!(out, "{pad}    {{");
                    self.non_null = before.clone();
                    if let IrExpr::Local(lv, _) = expr {
                        self.non_null
                            .narrowed_int_locals
                            .insert(*lv, keys.iter().copied().collect());
                    } else if let IrExpr::ArrayLength(arr) = expr
                        && let IrExpr::Local(lv, _) = arr.as_ref()
                    {
                        self.non_null
                            .narrowed_array_lengths
                            .insert(*lv, keys.iter().copied().collect());
                    }
                    for s in body {
                        self.emit_structured_stmt(s, indent + 2, out)?;
                    }
                    if !definitely_terminates(body) {
                        let _ = writeln!(out, "{pad}        break;");
                    }
                    let _ = writeln!(out, "{pad}    }}");
                }
                if !default.is_empty() {
                    let _ = writeln!(out, "{pad}    default: {{");
                    self.non_null = before.clone();
                    for s in default {
                        self.emit_structured_stmt(s, indent + 2, out)?;
                    }
                    if !definitely_terminates(default) {
                        let _ = writeln!(out, "{pad}        break;");
                    }
                    let _ = writeln!(out, "{pad}    }}");
                }
                let _ = writeln!(out, "{pad}}}");
                self.non_null = before;
                for (_, body) in cases {
                    invalidate_non_null_in_stmts(body, &mut self.non_null);
                }
                invalidate_non_null_in_stmts(default, &mut self.non_null);
                Ok(())
            }
            StructuredStmt::Labeled { label, body } => {
                let mut labels = vec![*label];
                let mut cur = body.as_ref();
                while let StructuredStmt::Labeled {
                    label: inner,
                    body: inner_body,
                } = cur
                {
                    labels.push(*inner);
                    cur = inner_body.as_ref();
                }
                let res = if matches!(cur, StructuredStmt::For { .. }) {
                    self.emit_for_stmt(cur, &labels, indent, out)
                } else {
                    let before_labeled = if matches!(
                        cur,
                        StructuredStmt::While { .. } | StructuredStmt::DoWhile { .. }
                    ) && labels
                        .iter()
                        .any(|&l| has_break_label(std::slice::from_ref(cur), l))
                    {
                        let mut b = self.non_null.clone();
                        invalidate_non_null_in_stmts(std::slice::from_ref(cur), &mut b);
                        Some(b)
                    } else {
                        None
                    };
                    for &l in &labels {
                        let _ = writeln!(out, "{pad}$L{l}:");
                    }
                    let r = self.emit_structured_stmt(cur, indent, out);
                    if let Some(b) = before_labeled {
                        self.non_null = b;
                    }
                    r
                };
                for l in labels {
                    if let Some(fields) = self.break_narrowed_fields.remove(&l) {
                        for (k, vals) in fields {
                            self.non_null
                                .narrowed_int_fields
                                .entry(k)
                                .and_modify(|cur_vals| cur_vals.extend(vals.iter().copied()))
                                .or_insert(vals);
                        }
                    }
                }
                res
            }
            StructuredStmt::Break => {
                let _ = writeln!(out, "{pad}break;");
                Ok(())
            }
            StructuredStmt::BreakLabel(label) => {
                if !self.non_null.narrowed_int_fields.is_empty() {
                    let entry = self.break_narrowed_fields.entry(*label).or_default();
                    for (k, vals) in &self.non_null.narrowed_int_fields {
                        entry
                            .entry(k.clone())
                            .and_modify(|cur_vals| cur_vals.extend(vals.iter().copied()))
                            .or_insert_with(|| vals.clone());
                    }
                }
                let _ = writeln!(out, "{pad}break $L{label};");
                Ok(())
            }
            StructuredStmt::Continue => {
                let _ = writeln!(out, "{pad}continue;");
                Ok(())
            }
            StructuredStmt::ContinueLabel(label) => {
                let _ = writeln!(out, "{pad}continue $L{label};");
                Ok(())
            }
            StructuredStmt::Return(val) => self.emit_return(val.as_ref(), indent, out),
            StructuredStmt::ReturnBool(cond) => {
                let c = self.emit_cond(cond)?;
                if self.ir.return_type == ReturnType::Type(FieldType::Base(BaseType::Boolean)) {
                    let _ = writeln!(out, "{pad}return {c};");
                } else {
                    let _ = writeln!(out, "{pad}return ({c}) ? 1 : 0;");
                }
                Ok(())
            }
            StructuredStmt::Throw(ex) => {
                let e = self.emit_expr(ex)?;
                let _ = writeln!(out, "{pad}throw {e};");
                Ok(())
            }
            StructuredStmt::Dispatch { entry_block, cases } => {
                let _ = writeln!(out, "{pad}let $pc: number = {entry_block};");
                let _ = writeln!(out, "{pad}$dispatch: while (true) {{");

                // Group distinct non-empty exception edge lists across cases so we emit at most
                // ONE hoisted `try { switch ($pc) { ... } } catch ($ex)` instead of duplicating
                // `try/catch` inside every single case!
                let mut edge_groups: Vec<(Vec<lazarus_ir::BlockExceptionEdge>, Vec<u32>)> =
                    Vec::new();
                let mut unprotected_ids: Vec<u32> = Vec::new();
                for c in cases {
                    if c.exception_edges.is_empty() {
                        unprotected_ids.push(c.block_id);
                    } else if let Some((_, ids)) = edge_groups
                        .iter_mut()
                        .find(|(edges, _)| edges.as_slice() == c.exception_edges.as_slice())
                    {
                        ids.push(c.block_id);
                    } else {
                        edge_groups.push((c.exception_edges.clone(), vec![c.block_id]));
                    }
                }

                if edge_groups.is_empty() {
                    let _ = writeln!(out, "{pad}    switch ($pc) {{");
                    for case in cases {
                        self.non_null.clear();
                        self.emit_dispatch_case(case, indent + 2, false, out)?;
                    }
                    let _ = writeln!(
                        out,
                        "{pad}        default: throw new Error('Invalid $pc: ' + $pc);"
                    );
                    let _ = writeln!(out, "{pad}    }}");
                } else {
                    let _ = writeln!(out, "{pad}    try {{");
                    let _ = writeln!(out, "{pad}        switch ($pc) {{");
                    for case in cases {
                        self.non_null.clear();
                        self.emit_dispatch_case(case, indent + 3, false, out)?;
                    }
                    let _ = writeln!(
                        out,
                        "{pad}            default: throw new Error('Invalid $pc: ' + $pc);"
                    );
                    let _ = writeln!(out, "{pad}        }}");
                    let _ = writeln!(out, "{pad}    }} catch ($ex: unknown) {{");
                    if self.tracks_fiber {
                        self.imports.use_jvm_val("ObjectOps");
                        let _ = writeln!(out, "{pad}        ObjectOps.setFiber($fiber);");
                    }
                    if edge_groups.len() == 1 {
                        let (edges, protected_ids) = &edge_groups[0];
                        if unprotected_ids.is_empty() {
                            self.emit_dispatch_catch_body(edges, indent + 2, out);
                        } else if unprotected_ids.len() <= protected_ids.len() {
                            let guard = unprotected_ids
                                .iter()
                                .map(|id| format!("$pc !== {id}"))
                                .collect::<Vec<_>>()
                                .join(" && ");
                            let _ = writeln!(out, "{pad}        if ({guard}) {{");
                            self.emit_dispatch_catch_body(edges, indent + 3, out);
                            let _ = writeln!(out, "{pad}        }}");
                            let _ = writeln!(out, "{pad}        throw $ex;");
                        } else {
                            let guard = protected_ids
                                .iter()
                                .map(|id| format!("$pc === {id}"))
                                .collect::<Vec<_>>()
                                .join(" || ");
                            let _ = writeln!(out, "{pad}        if ({guard}) {{");
                            self.emit_dispatch_catch_body(edges, indent + 3, out);
                            let _ = writeln!(out, "{pad}        }}");
                            let _ = writeln!(out, "{pad}        throw $ex;");
                        }
                    } else {
                        let _ = writeln!(out, "{pad}        switch ($pc) {{");
                        for (edges, ids) in &edge_groups {
                            for id in ids {
                                let _ = writeln!(out, "{pad}            case {id}:");
                            }
                            let _ = writeln!(out, "{pad}            {{");
                            self.emit_dispatch_catch_body(edges, indent + 4, out);
                            let _ = writeln!(out, "{pad}            }}");
                        }
                        let _ = writeln!(out, "{pad}            default: throw $ex;");
                        let _ = writeln!(out, "{pad}        }}");
                    }
                    let _ = writeln!(out, "{pad}    }}");
                }
                let _ = writeln!(out, "{pad}}}");
                Ok(())
            }
        }
    }

    fn emit_for_stmt(
        &mut self,
        st: &StructuredStmt,
        labels: &[u32],
        indent: usize,
        out: &mut String,
    ) -> Result<()> {
        let StructuredStmt::For {
            init,
            cond,
            step,
            body,
        } = st
        else {
            unreachable!();
        };
        let pad = "    ".repeat(indent);
        let loop_local = self.scope.loop_local(init.as_deref());
        if labels.is_empty() {
            if let Some(fill) = self.array_fills.recognize(st)
                && loop_local == Some(fill.index)
            {
                return self.emit_array_fill(fill, indent, out);
            }
            if let Some(copy) = unsafe_copy::float_copy(st)
                && loop_local == Some(copy.index)
            {
                let src = self.emit_expr(copy.source)?;
                let recv = self.emit_receiver(copy.receiver, "sun/misc/Unsafe")?;
                let base = self.emit_expr(copy.address)?;
                // The JVM evaluates the array length before touching the receiver or its native address.
                let _ = writeln!(
                    out,
                    "{pad}if ({src}!.length !== 0) {recv}.putFloatArray({base}, {src}!);"
                );
                return Ok(());
            }
        }
        // a variable living past the loop, declared by its assignment here; must precede any
        // loop label since JS/TS forbids labeling a lexical `let` declaration.
        let declares = init
            .as_deref()
            .is_some_and(|st| self.scope.declares(st).is_some());
        let init_s = match init {
            Some(st) if declares => {
                self.emit_ir_stmt(st, indent, out)?;
                String::new()
            }
            Some(st) => {
                let raw = self.emit_ir_stmt_inline(st)?;
                if let Some(dst) = loop_local {
                    // TypeScript infers a `let` from its initializer *after* narrowing,
                    // so `let x = a.next` under `a.next !== null` would reject a later
                    // `x = x.next`; reference locals carry their declared type.
                    let ty = self.local_type(dst);
                    let name = self.local_name(dst);
                    let prefix = format!("{name} = ");
                    match (&ty, raw.strip_prefix(&prefix)) {
                        (IrType::Ref(_) | IrType::Array(_), Some(rhs)) => {
                            let ts_ty = ir_type_to_ts(
                                &ty,
                                self.resolver,
                                self.internal_classes,
                                self.imports,
                            );
                            let ts_ty = self.place_ts(
                                generics::Loc::Local(self.method_key(), dst),
                                &ty,
                                ts_ty,
                            );
                            format!("let {name}: {ts_ty} = {rhs}")
                        }
                        _ => format!("let {raw}"),
                    }
                } else {
                    raw
                }
            }
            None => String::new(),
        };
        if let Some(st) = step {
            invalidate_non_null_in_ir(st, &mut self.non_null);
        }
        invalidate_non_null_in_stmts(body, &mut self.non_null);
        let before = self.non_null.clone();
        let c = self.emit_cond(cond)?;
        let step_s = match step {
            Some(st) => match counting_step(cond, st) {
                Some((lv, by)) if by != 1 && by != -1 && !self.address_locals.contains(&lv) => {
                    let (sign, by) = if by < 0 { ('-', -by) } else { ('+', by) };
                    format!("{} {sign}= {by}", self.local_name(lv))
                }
                _ => self.emit_ir_stmt_inline(st)?,
            },
            None => String::new(),
        };
        for &l in labels {
            let _ = writeln!(out, "{pad}$L{l}:");
        }
        let _ = writeln!(out, "{pad}for ({init_s}; {c}; {step_s}) {{");
        self.non_null = before.clone();
        self.non_null.apply_cond_facts(cond, true);
        for s in body {
            self.emit_structured_stmt(s, indent + 1, out)?;
        }
        let _ = writeln!(out, "{pad}}}");
        self.non_null = before;
        if !has_break_at_depth0(body) && !labels.iter().any(|&l| has_break_label(body, l)) {
            self.non_null.apply_cond_facts(cond, false);
        }
        Ok(())
    }

    /// Gives the temps (`$tN`) and stack registers (`$sN_x`) still left in a method names drawn
    /// from what they hold (`const bridgedHeight = World3D.getBridgedHeight(...)`), as a person
    /// would, instead of the lifter's slot numbers. Applied to the finished method text: those
    /// tokens only ever appear as identifiers there.
    fn name_synthetic_variables(&mut self, structured: &[StructuredStmt], out: &mut String) {
        if !out.contains("$t") && !out.contains("$s") {
            return;
        }
        let mut firsts: Vec<(String, IrExpr)> = Vec::new();
        collect_first_assignments(structured, &mut firsts);
        let mut taken: HashSet<String> = self
            .param_var_names
            .values()
            .chain(self.local_var_names.values())
            .chain(self.stack_reg_alias.values())
            .cloned()
            .collect();
        for helper in SYNTHETIC_NAME_DENYLIST {
            taken.insert((*helper).to_string());
        }
        // Identifiers the method already uses (imports, helpers) must not be shadowed.
        for word in out.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '$')) {
            if !word.is_empty() && !word.starts_with('$') {
                taken.insert(word.to_string());
            }
        }
        let mut names: HashMap<String, String> = HashMap::new();
        for (token, value) in &firsts {
            if names.contains_key(token) || !out.contains(token.as_str()) {
                continue;
            }
            let base = self.suggest_variable_name(value);
            let name = unique_name(&base, &taken);
            taken.insert(name.clone());
            names.insert(token.clone(), name);
        }
        // Anything without an assignment in the body (a handler's exception register).
        let mut i = 0;
        let bytes = out.as_bytes();
        let mut extra: Vec<String> = Vec::new();
        while i + 1 < bytes.len() {
            if bytes[i] == b'$' && (bytes[i + 1] == b't' || bytes[i + 1] == b's') {
                let end = synthetic_token_end(bytes, i);
                if end > i + 2 {
                    let tok = &out[i..end];
                    if !names.contains_key(tok) && !extra.iter().any(|e| e == tok) {
                        extra.push(tok.to_string());
                    }
                }
                i = end.max(i + 1);
            } else {
                i += 1;
            }
        }
        for tok in extra {
            let base = if tok.starts_with("$s0_r") {
                "caught".to_string()
            } else {
                "value".to_string()
            };
            let name = unique_name(&base, &taken);
            taken.insert(name.clone());
            names.insert(tok, name);
        }
        *out = rename_synthetic_tokens(out, &names);
    }

    /// A readable name for a variable holding `value`.
    fn suggest_variable_name(&self, value: &IrExpr) -> String {
        let lower_first = |s: &str| -> String {
            let mut cs = s.chars();
            match cs.next() {
                Some(c) => c.to_lowercase().collect::<String>() + cs.as_str(),
                None => String::new(),
            }
        };
        let simple_class = |cls: &str| -> String {
            let simple = if self.internal_classes.contains(cls) {
                self.resolver.classes[cls].ts_name.clone()
            } else {
                cls.rsplit('/').next().unwrap_or(cls).to_string()
            };
            lower_first(&simple)
        };
        let name = match value {
            IrExpr::GetStatic { field, .. } | IrExpr::GetField { field, .. } => self
                .resolver
                .resolve_field(&field.owner, &field.name, &field.descriptor)
                .map(|f| f.ts_name.clone())
                .unwrap_or_else(|| field.name.clone()),
            IrExpr::Invoke { method, .. } => {
                let m = if self.internal_classes.contains(&method.owner) {
                    self.resolver
                        .resolve_method(&method.owner, &method.name, &method.descriptor)
                        .map(|r| r.ts_name.clone())
                        .unwrap_or_else(|| method.name.clone())
                } else {
                    method.name.clone()
                };
                let stripped = [
                    "get", "is", "has", "load", "read", "find", "create", "new", "to", "compute",
                    "calc",
                ]
                .iter()
                .find_map(|p| {
                    m.strip_prefix(p)
                        .filter(|rest| rest.chars().next().is_some_and(|c| c.is_ascii_uppercase()))
                });
                match stripped {
                    Some(rest) => lower_first(rest),
                    None => format!("{m}Result"),
                }
            }
            IrExpr::NewObject { class, .. }
            | IrExpr::NewExternal { class, .. }
            | IrExpr::Alloc(class) => simple_class(class),
            IrExpr::NewArray { .. } | IrExpr::ArrayInit { .. } | IrExpr::MultiANewArray { .. } => {
                "array".to_string()
            }
            IrExpr::ArrayLoad {
                elem: ArrayElemType::Array(inner),
                ..
            } => match inner.as_ref() {
                ArrayElemType::Array(component)
                    if matches!(component.as_ref(), ArrayElemType::Array(_)) =>
                {
                    "slice"
                }
                ArrayElemType::Array(_) => "plane",
                _ => "row",
            }
            .to_string(),
            IrExpr::ArrayLoad { .. } => "element".to_string(),
            IrExpr::ArrayLength(_) => "length".to_string(),
            IrExpr::CheckCast { expr, .. } => return self.suggest_variable_name(expr),
            IrExpr::Local(lv, _) => format!("{}Copy", self.local_name_peek(*lv)),
            IrExpr::StringConst(_) | IrExpr::StringConcat(_) => "text".to_string(),
            IrExpr::This(_) => "self".to_string(),
            IrExpr::InstanceOf { .. } => "matches".to_string(),
            _ => "value".to_string(),
        };
        let clean: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if clean.is_empty() || clean.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            "value".to_string()
        } else {
            clean
        }
    }

    /// A local's emitted name without recording anything.
    fn local_name_peek(&self, lv: LocalVar) -> String {
        self.local_var_names
            .get(&lv)
            .or_else(|| self.param_var_names.get(&lv))
            .cloned()
            .unwrap_or_else(|| "local".to_string())
    }

    /// Binds a catch body's exception register to a `const` of its own when that is the only
    /// value it carries: nothing in the body assigns it and nothing outside a catch reads it.
    /// Returns the name, now aliased for the body, or None to keep the register (and then reads
    /// in the body see the register, not an enclosing catch's name). Either way the caller puts
    /// back what [`Self::enter_catch`] returned once the body is emitted.
    fn bind_caught_exception(
        &mut self,
        body: &[StructuredStmt],
        ex_reg: StackReg,
    ) -> Option<String> {
        if self.ex_reg_read_outside_catches || assigns_stack_reg_in_stmts(body, ex_reg) {
            self.stack_reg_alias.remove(&ex_reg);
            return None;
        }
        let taken: HashSet<&str> = self
            .param_var_names
            .values()
            .chain(self.local_var_names.values())
            .chain(self.stack_reg_alias.values())
            .map(String::as_str)
            .collect();
        // A class can be named `e` too (RuneScape Classic's jagex/client/e): the body may refer to it.
        let names_a_class = |n: &str| self.resolver.classes.values().any(|c| c.ts_name == n);
        let name = (1..)
            .map(|n| {
                if n == 1 {
                    "e".to_string()
                } else {
                    format!("e{n}")
                }
            })
            .find(|n| !taken.contains(n.as_str()) && !names_a_class(n))?;
        self.stack_reg_alias.insert(ex_reg, name.clone());
        Some(name)
    }

    /// The name an enclosing catch gave the exception register, saved before a nested catch
    /// binds its own exception (a catch inside a catch body must not read the outer one).
    fn enter_catch(&self, ex_reg: StackReg) -> Option<String> {
        self.stack_reg_alias.get(&ex_reg).cloned()
    }

    /// Puts back the enclosing catch's name (or none) after a catch body.
    fn leave_catch(&mut self, ex_reg: StackReg, outer: Option<String>) {
        match outer {
            Some(name) => {
                self.stack_reg_alias.insert(ex_reg, name);
            }
            None => {
                self.stack_reg_alias.remove(&ex_reg);
            }
        }
    }

    /// `body` without a closing `return;` left unwritten (`tail_returns`).
    fn shown<'b>(&self, body: &'b [StructuredStmt]) -> &'b [StructuredStmt] {
        match body {
            [rest @ .., last] if self.tail_returns.contains(&(last as *const _)) => rest,
            all => all,
        }
    }

    fn emit_try_catch(
        &mut self,
        try_body: &[StructuredStmt],
        catches: &[StructuredCatch],
        indent: usize,
        out: &mut String,
    ) -> Result<()> {
        let pad = "    ".repeat(indent);
        let _ = writeln!(out, "{pad}try {{");
        let before_try = self.non_null.clone();
        for s in try_body {
            self.emit_structured_stmt(s, indent + 1, out)?;
        }
        self.non_null = before_try;
        invalidate_non_null_in_stmts(try_body, &mut self.non_null);

        // A `synchronized` block's release (`lazarus_cfg::FINALLY_CATCH`).
        if let [c] = catches
            && c.catch_type.as_deref() == Some(lazarus_cfg::FINALLY_CATCH)
        {
            let _ = writeln!(out, "{pad}}} finally {{");
            for s in &c.body {
                self.emit_structured_stmt(s, indent + 1, out)?;
            }
            let _ = writeln!(out, "{pad}}}");
            return Ok(());
        }

        let ex_reg = StackReg {
            slot: 0,
            bucket: TypeBucket::Ref,
        };
        let s0_ty = self.ir.stack_regs.get(&ex_reg).cloned();
        let ex_reg_name = stack_reg_name(ex_reg);

        let before_catches = self.non_null.clone();
        // A different catch reading its own exception does not make this one live on exit.
        let shared_exception =
            self.ex_reg_read_outside_catches && self.used_stack_regs.contains(&ex_reg);

        // Clean single catch-all block (`catch ($ex)` or `catch {}` if empty)
        if catches.len() == 1
            && matches!(
                catches[0].catch_type.as_deref(),
                None | Some("java/lang/Throwable") | Some("java/lang/Exception")
            )
        {
            let body = strip_discarded_ex_stmt(&catches[0].body, ex_reg);
            let ex_live_after = shared_exception && !stmts_always_exit(body);
            if self.shown(body).is_empty() && !ex_live_after {
                if self.tracks_fiber {
                    self.imports.use_jvm_val("ObjectOps");
                    let _ = writeln!(out, "{pad}}} catch {{");
                    let _ = writeln!(out, "{pad}    ObjectOps.setFiber($fiber);");
                    let _ = writeln!(out, "{pad}}}");
                } else {
                    let _ = writeln!(out, "{pad}}} catch {{}}");
                }
                return Ok(());
            }
            if !ex_live_after && let Some((bind, rest)) = extract_direct_catch_local(body, ex_reg) {
                let _ = writeln!(out, "{pad}}} catch ($ex: unknown) {{");
                if self.tracks_fiber {
                    self.imports.use_jvm_val("ObjectOps");
                    let _ = writeln!(out, "{pad}    ObjectOps.setFiber($fiber);");
                }
                self.emit_direct_catch_binding(bind, indent + 1, out);
                for s in rest {
                    self.emit_structured_stmt(s, indent + 1, out)?;
                }
                let _ = writeln!(out, "{pad}}}");
                self.non_null = before_catches;
                invalidate_non_null_in_stmts(body, &mut self.non_null);
                return Ok(());
            }
            let needs_ex = stack_reg_read_outside_catches(body, ex_reg) || ex_live_after;
            let outer_alias = self.enter_catch(ex_reg);
            if needs_ex {
                let _ = writeln!(out, "{pad}}} catch ($ex: unknown) {{");
                if self.tracks_fiber {
                    self.imports.use_jvm_val("ObjectOps");
                    let _ = writeln!(out, "{pad}    ObjectOps.setFiber($fiber);");
                }
                if let Some(ty) = &s0_ty {
                    let ts_ty =
                        ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports);
                    if let Some(name) = self.bind_caught_exception(body, ex_reg) {
                        let _ = writeln!(out, "{pad}    const {name} = $ex as {ts_ty};");
                    } else {
                        let _ = writeln!(out, "{pad}    {ex_reg_name} = $ex as {ts_ty};");
                    }
                }
            } else {
                let _ = writeln!(out, "{pad}}} catch {{");
                if self.tracks_fiber {
                    self.imports.use_jvm_val("ObjectOps");
                    let _ = writeln!(out, "{pad}    ObjectOps.setFiber($fiber);");
                }
            }
            for s in body {
                self.emit_structured_stmt(s, indent + 1, out)?;
            }
            self.leave_catch(ex_reg, outer_alias);
            let _ = writeln!(out, "{pad}}}");
            self.non_null = before_catches;
            invalidate_non_null_in_stmts(body, &mut self.non_null);
            return Ok(());
        }

        let _ = writeln!(out, "{pad}}} catch ($ex: unknown) {{");
        if self.tracks_fiber {
            self.imports.use_jvm_val("ObjectOps");
            let _ = writeln!(out, "{pad}    ObjectOps.setFiber($fiber);");
        }
        // Typed catches that all do nothing: rethrow what none of them takes. (One that only
        // returns leaves no exception for a later read of the shared register.)
        if catches.iter().all(|c| {
            let body = strip_discarded_ex_stmt(&c.body, ex_reg);
            self.shown(body).is_empty() && (!shared_exception || stmts_always_exit(body))
        }) {
            let conds: Vec<String> = catches
                .iter()
                .map(|c| self.emit_catch_match(c.catch_type.as_deref()))
                .collect();
            if !conds.iter().any(|c| c == "true") {
                let _ = writeln!(out, "{pad}    if (!({})) {{", conds.join(" || "));
                let _ = writeln!(out, "{pad}        throw $ex;");
                let _ = writeln!(out, "{pad}    }}");
            }
            let _ = writeln!(out, "{pad}}}");
            self.non_null = before_catches;
            return Ok(());
        }
        let mut has_catch_all = false;
        for (i, c) in catches.iter().enumerate() {
            self.non_null = before_catches.clone();
            let cond = self.emit_catch_match(c.catch_type.as_deref());
            if cond == "true" {
                has_catch_all = true;
                if i == 0 {
                    let _ = writeln!(out, "{pad}    {{");
                } else {
                    let _ = writeln!(out, "{pad}    }} else {{");
                }
            } else if i == 0 {
                let _ = writeln!(out, "{pad}    if ({cond}) {{");
            } else {
                let _ = writeln!(out, "{pad}    }} else if ({cond}) {{");
            }
            let body = strip_discarded_ex_stmt(&c.body, ex_reg);
            let ex_live_after = shared_exception && !stmts_always_exit(body);
            if !ex_live_after && let Some((bind, rest)) = extract_direct_catch_local(body, ex_reg) {
                self.emit_direct_catch_binding(bind, indent + 2, out);
                for s in rest {
                    self.emit_structured_stmt(s, indent + 2, out)?;
                }
            } else {
                let outer_alias = self.enter_catch(ex_reg);
                if (stack_reg_read_outside_catches(body, ex_reg) || ex_live_after)
                    && let Some(ty) = &s0_ty
                {
                    // A typed catch knows the exception's class; a catch-all only the register's.
                    let ts_ty = match c.catch_type.as_deref() {
                        Some(cls) if cls != "java/lang/Throwable" => ir_type_to_ts(
                            &IrType::Ref(cls.to_string()),
                            self.resolver,
                            self.internal_classes,
                            self.imports,
                        ),
                        _ => ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports),
                    };
                    if let Some(name) = self.bind_caught_exception(body, ex_reg) {
                        let _ = writeln!(out, "{pad}        const {name} = $ex as {ts_ty};");
                    } else {
                        let reg_ts_ty =
                            ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports);
                        // Inside `if ($ex instanceof E)`, TS narrows `$ex` to `E`; if `$s0` is
                        // reused across try/catch for a disjoint type, cast via `unknown`.
                        let cast = if cond != "true" && reg_ts_ty != ts_ty && reg_ts_ty != "unknown"
                        {
                            format!("$ex as unknown as {reg_ts_ty}")
                        } else {
                            format!("$ex as {reg_ts_ty}")
                        };
                        let _ = writeln!(out, "{pad}        {ex_reg_name} = {cast};");
                    }
                }
                for s in body {
                    self.emit_structured_stmt(s, indent + 2, out)?;
                }
                self.leave_catch(ex_reg, outer_alias);
            }
            if has_catch_all {
                break;
            }
        }
        if !has_catch_all {
            let _ = writeln!(out, "{pad}    }} else {{");
            let _ = writeln!(out, "{pad}        throw $ex;");
        }
        let _ = writeln!(out, "{pad}    }}");
        let _ = writeln!(out, "{pad}}}");
        self.non_null = before_catches;
        for c in catches {
            invalidate_non_null_in_stmts(&c.body, &mut self.non_null);
        }
        Ok(())
    }

    /// `bind`: `dst = $s0`, the catch body's first statement.
    fn emit_direct_catch_binding(&mut self, bind: &IrStmt, indent: usize, out: &mut String) {
        let IrStmt::AssignLocal { dst, .. } = *bind else {
            unreachable!("a catch binding assigns a local");
        };
        let decl = self.scope.declares(bind);
        let pad = "    ".repeat(indent);
        let name = self.local_name(dst);
        let target_ty = self.local_type(dst);
        let cast_ty = match &target_ty {
            IrType::Ref(cls) => {
                non_null_class_ts(cls, self.resolver, self.internal_classes, self.imports)
            }
            _ => ir_type_to_ts(
                &target_ty,
                self.resolver,
                self.internal_classes,
                self.imports,
            ),
        };
        if let Some(is_const) = decl {
            let kw = if is_const { "const" } else { "let" };
            if is_const {
                let _ = writeln!(out, "{pad}{kw} {name} = $ex as {cast_ty};");
            } else {
                let ts_ty = ir_type_to_ts(
                    &target_ty,
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                );
                let _ = writeln!(out, "{pad}{kw} {name}: {ts_ty} = $ex as {cast_ty};");
            }
        } else {
            let _ = writeln!(out, "{pad}{name} = $ex as {cast_ty};");
        }
        if matches!(target_ty, IrType::Ref(_)) {
            self.non_null.locals.insert(dst);
        }
    }

    fn emit_dispatch_catch_body(
        &mut self,
        edges: &[lazarus_ir::BlockExceptionEdge],
        indent: usize,
        out: &mut String,
    ) {
        let pad = "    ".repeat(indent);
        let ex_reg = StackReg {
            slot: 0,
            bucket: TypeBucket::Ref,
        };
        let s0_ty = self.ir.stack_regs.get(&ex_reg).cloned();
        let ex_reg_name = stack_reg_name(ex_reg);
        let mut has_catch_all = false;
        for edge in edges {
            let cond = self.emit_catch_match(edge.catch_type.as_deref());
            if cond == "true" {
                has_catch_all = true;
                if let Some(ty) = &s0_ty {
                    let ts_ty =
                        ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports);
                    let _ = writeln!(out, "{pad}{ex_reg_name} = $ex as {ts_ty};");
                }
                let _ = writeln!(out, "{pad}$pc = {};", edge.handler_block);
                let _ = writeln!(out, "{pad}continue $dispatch;");
                break;
            }
            let _ = writeln!(out, "{pad}if ({cond}) {{");
            if let Some(ty) = &s0_ty {
                let ts_ty = ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports);
                let cast = if ts_ty != "unknown"
                    && edge.catch_type.as_deref() != Some("java/lang/Throwable")
                {
                    format!("$ex as unknown as {ts_ty}")
                } else {
                    format!("$ex as {ts_ty}")
                };
                let _ = writeln!(out, "{pad}    {ex_reg_name} = {cast};");
            }
            let _ = writeln!(out, "{pad}    $pc = {};", edge.handler_block);
            let _ = writeln!(out, "{pad}    continue $dispatch;");
            let _ = writeln!(out, "{pad}}}");
        }
        if !has_catch_all {
            let _ = writeln!(out, "{pad}throw $ex;");
        }
    }

    fn emit_dispatch_case(
        &mut self,
        case: &DispatchCase,
        indent: usize,
        emit_case_try: bool,
        out: &mut String,
    ) -> Result<()> {
        let pad = "    ".repeat(indent);
        let _ = writeln!(out, "{pad}case {}: {{", case.block_id);
        let wrap_try = emit_case_try && !case.exception_edges.is_empty();
        let inner_indent = if !wrap_try {
            indent + 1
        } else {
            let _ = writeln!(out, "{pad}    try {{");
            indent + 2
        };

        for st in &case.stmts {
            self.emit_ir_stmt(st, inner_indent, out)?;
        }
        self.emit_dispatch_terminator(&case.terminator, inner_indent, out)?;

        if wrap_try {
            let _ = writeln!(out, "{pad}    }} catch ($ex: unknown) {{");
            if self.tracks_fiber {
                self.imports.use_jvm_val("ObjectOps");
                let _ = writeln!(out, "{pad}        ObjectOps.setFiber($fiber);");
            }
            self.emit_dispatch_catch_body(&case.exception_edges, indent + 2, out);
            let _ = writeln!(out, "{pad}    }}");
        }

        let _ = writeln!(out, "{pad}}}");
        Ok(())
    }

    fn emit_catch_match(&mut self, catch_type: Option<&str>) -> String {
        match catch_type {
            None | Some("java/lang/Throwable") | Some("java/lang/Exception") => "true".to_string(),
            Some("java/lang/RuntimeException") => {
                self.imports.use_jvm_val("isJavaRuntimeException");
                "isJavaRuntimeException($ex)".to_string()
            }
            Some(cls) => {
                if self.internal_classes.contains(cls) {
                    self.imports.use_internal_val(cls);
                    let name = &self.resolver.classes[cls].ts_name;
                    format!("$ex instanceof {name}")
                } else {
                    self.imports.use_jdk_val(cls);
                    format!("$ex instanceof {}", self.imports.jdk_symbol(cls))
                }
            }
        }
    }

    fn emit_dispatch_terminator(
        &mut self,
        term: &IrTerminator,
        indent: usize,
        out: &mut String,
    ) -> Result<()> {
        let pad = "    ".repeat(indent);
        match term {
            IrTerminator::Goto(t) => {
                let _ = writeln!(out, "{pad}$pc = {t};");
                let _ = writeln!(out, "{pad}continue $dispatch;");
            }
            IrTerminator::CondBranch {
                cond,
                true_target,
                false_target,
            } => {
                let c = self.emit_cond(cond)?;
                let _ = writeln!(out, "{pad}$pc = ({c}) ? {true_target} : {false_target};");
                let _ = writeln!(out, "{pad}continue $dispatch;");
            }
            IrTerminator::Switch {
                expr,
                cases,
                default_target,
            } => {
                let e = self.emit_expr(expr)?;
                let key_type = self.comparison_int_type(expr);
                let _ = writeln!(out, "{pad}switch ({e}) {{");
                for &(k, t) in cases {
                    let k = self.imports.int_literal(k, key_type);
                    let _ = writeln!(out, "{pad}    case {k}: $pc = {t}; continue $dispatch;");
                }
                let _ = writeln!(
                    out,
                    "{pad}    default: $pc = {default_target}; continue $dispatch;"
                );
                let _ = writeln!(out, "{pad}}}");
            }
            IrTerminator::Return(v) => {
                self.emit_return(v.as_ref(), indent, out)?;
            }
            IrTerminator::Throw(e) => {
                let s = self.emit_expr(e)?;
                let _ = writeln!(out, "{pad}throw {s};");
            }
            IrTerminator::Unreachable => {
                let _ = writeln!(out, "{pad}throw new Error('Unreachable');");
            }
        }
        Ok(())
    }

    fn emit_return(&mut self, val: Option<&IrExpr>, indent: usize, out: &mut String) -> Result<()> {
        let pad = "    ".repeat(indent);
        match (&self.ir.return_type, val) {
            (ReturnType::Void, _) | (_, None) => {
                let _ = writeln!(out, "{pad}return;");
            }
            (ReturnType::Type(ft), Some(expr)) => {
                let mkey = (
                    self.cf.this_class.clone(),
                    self.method.name.clone(),
                    self.method.descriptor.clone(),
                );
                let ret_is_nn = self.non_null_sigs.non_null_returns.contains(&mkey);
                let operand = self
                    .generics
                    .signature_members
                    .methods
                    .get(&mkey)
                    .and_then(|s| s.result.as_ref());
                let element_arg = self.collection_result_arg(&mkey);
                let e = if let Some(ty) = element_arg.and_then(generics::Arg::ir_type) {
                    self.emit_contextual_expr(expr, &ty)?
                } else {
                    self.emit_member_value(expr, ft, operand)?
                };
                let e = if self
                    .generics
                    .signature_members
                    .variable_results
                    .contains(&mkey)
                {
                    self.emit_variable_member(expr, ft, e)
                } else {
                    e
                };
                let e = self.place_value(&generics::Loc::Return(mkey.clone()), expr, e);
                let e = if element_arg == Some(&generics::Arg::Var)
                    || self.generics.is_elem_return(&mkey)
                {
                    self.as_type_param(expr, e)
                } else {
                    e
                };
                let e = strip_outer_parens_safe(&e);
                if ret_is_nn && !self.expr_is_ts_non_null(expr) {
                    let _ = writeln!(out, "{pad}return {}!;", wrap_for_postfix(e));
                } else {
                    let _ = writeln!(out, "{pad}return {e};");
                }
            }
        }
        Ok(())
    }

    fn emit_ir_stmt_inline(&mut self, st: &IrStmt) -> Result<String> {
        if let IrStmt::AssignLocal { dst, value } = st
            && let IrExpr::BinOp { op, lhs, rhs, .. } = value
        {
            let name = self.local_name(*dst);
            match (op, lhs.as_ref(), rhs.as_ref()) {
                (BinOp::IAdd, IrExpr::Local(l, _), IrExpr::IntConst(1))
                | (BinOp::IAdd, IrExpr::IntConst(1), IrExpr::Local(l, _))
                | (BinOp::ISub, IrExpr::Local(l, _), IrExpr::IntConst(-1))
                    if *l == *dst =>
                {
                    return Ok(format!("{name}++"));
                }
                (BinOp::ISub, IrExpr::Local(l, _), IrExpr::IntConst(1))
                | (BinOp::IAdd, IrExpr::Local(l, _), IrExpr::IntConst(-1))
                | (BinOp::IAdd, IrExpr::IntConst(-1), IrExpr::Local(l, _))
                    if *l == *dst =>
                {
                    return Ok(format!("{name}--"));
                }
                _ => {}
            }
        }
        let mut buf = String::new();
        self.emit_ir_stmt(st, 0, &mut buf)?;
        Ok(buf.trim().trim_end_matches(';').to_string())
    }

    fn emit_ir_stmt(&mut self, st: &IrStmt, indent: usize, out: &mut String) -> Result<()> {
        let pad = "    ".repeat(indent);
        match st {
            IrStmt::AssignLocal { dst, value } if self.address_locals.contains(dst) => {
                let name = self.local_name(*dst);
                let line = if let Some((subtract, offset)) = address_locals::step(*dst, value) {
                    let k = self.emit_address_number(offset)?;
                    format!(
                        "{name} {} {}",
                        if subtract { "-=" } else { "+=" },
                        strip_outer_parens_safe(&k)
                    )
                } else {
                    let v = self.emit_address_number(value)?;
                    let v = strip_outer_parens_safe(&v);
                    if let Some(is_const) = self.scope.declares(st) {
                        format!(
                            "{} {name}: number = {v}",
                            if is_const { "const" } else { "let" }
                        )
                    } else {
                        format!("{name} = {v}")
                    }
                };
                let _ = writeln!(out, "{pad}{line};");
            }
            IrStmt::AssignLocal { dst, value } => {
                let name = self.local_name(*dst);
                let target_ty = self.local_type(*dst);
                let val_nn = self.expr_is_ts_non_null(value);
                let src_is_known_null = matches!(value, IrExpr::Null)
                    || matches!(value, IrExpr::Local(src, _) if self.non_null.null_locals.contains(src));
                self.non_null.null_locals.remove(dst);

                // Dense non-null local object array: `const models = new Array<Model>(len);`
                if self.non_null_elem_arrays.contains(dst)
                    && let IrExpr::NewArray {
                        elem: ArrayElemType::Ref(cls),
                        length,
                    } = value
                {
                    let len = self.emit_expr(length)?;
                    let len_clean = strip_outer_parens_safe(&len);
                    let elem_nn =
                        non_null_class_ts(cls, self.resolver, self.internal_classes, self.imports);
                    let rhs = format!("new Array<{elem_nn}>({len_clean})");
                    if let Some(is_const) = self.scope.declares(st) {
                        let kw = if is_const { "const" } else { "let" };
                        if is_const {
                            let _ = writeln!(out, "{pad}{kw} {name} = {rhs};");
                        } else {
                            let _ = writeln!(out, "{pad}{kw} {name}: Array<{elem_nn}> = {rhs};");
                        }
                    } else {
                        let _ = writeln!(out, "{pad}{name} = {rhs};");
                    }
                    self.non_null.locals.insert(*dst);
                    return Ok(());
                }

                // Inline `const`/`let` declaration at first assignment in single-block scope
                // `Object` locals are typed `unknown`, which TypeScript does not narrow to `null`.
                let nullable_ref = match &target_ty {
                    IrType::Ref(c) => c != "java/lang/Object",
                    IrType::Array(_) => true,
                    _ => false,
                };
                let null_only =
                    src_is_known_null && nullable_ref && self.force_wide_null.contains(dst);
                // TypeScript narrows a local to the literal `null` after `x = null` (or `x = y`
                // where `y` is narrowed to `null`), not after `x = null as T`; track it so a later
                // null test or dereference is noticed.
                let narrows_to_null = src_is_known_null && nullable_ref && !null_only;
                if let Some(is_const) = self.scope.declares(st) {
                    let place = generics::Loc::Local(self.method_key(), *dst);
                    // A `const` from `c ? 1 : 0` would get the literal type `0 | 1`, which a later
                    // redundant test narrows to `never`-overlapping literals (TS2367).
                    let needs_annot = !is_const
                        || matches!(value, IrExpr::Null | IrExpr::NewArray { .. })
                        || (target_ty == IrType::Int && matches!(value, IrExpr::Ternary { .. }))
                        || (matches!(
                            value,
                            IrExpr::Local(_, _)
                                | IrExpr::GetField { .. }
                                | IrExpr::CheckCast { .. }
                        ) && matches!(target_ty, IrType::Array(_) | IrType::Ref(_)))
                        || matches!(target_ty, IrType::Ref(ref c) if c == "java/lang/Object")
                        || (matches!(value, IrExpr::ArrayLoad { .. })
                            && matches!(target_ty, IrType::Float | IrType::Double))
                        || (matches!(target_ty, IrType::Array(_))
                            && self.safe_accesses.indexes_local(*dst));
                    let v = if null_only {
                        let ts_ty = ir_type_to_ts(
                            &target_ty,
                            self.resolver,
                            self.internal_classes,
                            self.imports,
                        );
                        let ts_ty = self.place_ts(place.clone(), &target_ty, ts_ty);
                        if matches!(value, IrExpr::Null) {
                            format!("(null as {ts_ty})")
                        } else {
                            let raw = self.emit_expr(value)?;
                            format!("({raw} as {ts_ty})")
                        }
                    } else if let IrExpr::ArrayInit { elem, elements } = value
                        && !needs_annot
                        && matches!(elem, ArrayElemType::Ref(_) | ArrayElemType::Array(_))
                        && elements.iter().any(|e| !matches!(e, IrExpr::Null))
                        && !self.stored_arrays.contains(dst)
                    {
                        // `[a, b]` without `as Array<T>`: TypeScript types it from its elements,
                        // which suits every use but a store of some other element into it
                        let v = self.emit_array_init(elem, elements)?;
                        self.place_value(&place, value, v)
                    } else {
                        let v = if needs_annot {
                            self.emit_contextual_expr(value, &target_ty)?
                        } else {
                            self.emit_expr_as_ir_type(value, &target_ty)?
                        };
                        self.place_value(&place, value, v)
                    };
                    let v_clean = strip_outer_parens_safe(&v);
                    let kw = if is_const { "const" } else { "let" };
                    if needs_annot {
                        let ts_ty = ir_type_to_ts(
                            &target_ty,
                            self.resolver,
                            self.internal_classes,
                            self.imports,
                        );
                        let ts_ty = self.place_ts(place, &target_ty, ts_ty);
                        let annot_ty = if is_const && matches!(value, IrExpr::NewArray { .. }) {
                            ts_ty.strip_suffix(" | null").unwrap_or(&ts_ty)
                        } else {
                            &ts_ty
                        };
                        let _ = writeln!(out, "{pad}{kw} {name}: {annot_ty} = {v_clean};");
                    } else {
                        let _ = writeln!(out, "{pad}{kw} {name} = {v_clean};");
                    }
                    if val_nn && !v.ends_with(" | null)") {
                        self.non_null.locals.insert(*dst);
                    } else {
                        self.non_null.locals.remove(dst);
                    }
                    if let IrExpr::IntConst(cv) = value {
                        self.non_null
                            .narrowed_int_locals
                            .insert(*dst, BTreeSet::from([*cv]));
                    } else {
                        self.non_null.narrowed_int_locals.remove(dst);
                    }
                    self.non_null.narrowed_array_lengths.remove(dst);
                    if narrows_to_null {
                        self.non_null.null_locals.insert(*dst);
                    }
                    return Ok(());
                }

                if self.native_bool_locals.contains(dst) {
                    let v =
                        self.emit_expr_as_field_type(value, &FieldType::Base(BaseType::Boolean))?;
                    let v_clean = strip_outer_parens_safe(&v);
                    let _ = writeln!(out, "{pad}{name} = {v_clean};");
                    self.non_null.locals.remove(dst);
                    self.non_null.narrowed_int_locals.remove(dst);
                    return Ok(());
                }

                // Compound bitwise assignment: `x = x ^ y` -> `x ^= y`
                if let IrExpr::BinOp { op, lhs, rhs, .. } = value
                    && matches!(lhs.as_ref(), IrExpr::Local(l, _) if *l == *dst)
                    && let Some(cop) = compound_bitwise_op(*op)
                {
                    let r = self.emit_operand_of(*op, rhs)?;
                    let r_clean = strip_outer_parens_safe(&r);
                    let _ = writeln!(out, "{pad}{name} {cop} {r_clean};");
                    self.non_null.locals.remove(dst);
                    self.non_null.narrowed_int_locals.remove(dst);
                    return Ok(());
                }

                let place = generics::Loc::Local(self.method_key(), *dst);
                let v = if null_only {
                    let ts_ty = ir_type_to_ts(
                        &target_ty,
                        self.resolver,
                        self.internal_classes,
                        self.imports,
                    );
                    let ts_ty = self.place_ts(place, &target_ty, ts_ty);
                    if matches!(value, IrExpr::Null) {
                        format!("(null as {ts_ty})")
                    } else {
                        let raw = self.emit_expr(value)?;
                        format!("({raw} as {ts_ty})")
                    }
                } else {
                    let v = self.emit_contextual_expr(value, &target_ty)?;
                    self.place_value(&place, value, v)
                };
                let v_clean = strip_outer_parens_safe(&v);
                let _ = writeln!(out, "{pad}{name} = {v_clean};");
                if narrows_to_null {
                    self.non_null.null_locals.insert(*dst);
                }
                if val_nn && !v.ends_with(" | null)") {
                    self.non_null.locals.insert(*dst);
                } else {
                    self.non_null.locals.remove(dst);
                }
                if let IrExpr::IntConst(cv) = value {
                    self.non_null
                        .narrowed_int_locals
                        .insert(*dst, BTreeSet::from([*cv]));
                } else {
                    self.non_null.narrowed_int_locals.remove(dst);
                }
                self.non_null.narrowed_array_lengths.remove(dst);
            }
            IrStmt::AssignTemp { id, ty, value } => {
                let val_nn = self.expr_is_ts_non_null(value);
                let place = generics::Loc::Temp(self.method_key(), *id);
                let declare =
                    self.inline_decl_temps.contains(id) && self.declared_inline_temps.insert(*id);
                let needs_annot = matches!(value, IrExpr::Null)
                    || matches!(ty, IrType::Ref(c) if c == "java/lang/Object")
                    || (matches!(ty, IrType::Array(_)) && self.safe_accesses.indexes_temp(*id));
                let v = if declare && !needs_annot {
                    self.emit_expr_as_ir_type(value, ty)?
                } else {
                    self.emit_contextual_expr(value, ty)?
                };
                let v = self.place_value(&place, value, v);
                let v_clean = strip_outer_parens_safe(&v);
                if declare {
                    if needs_annot {
                        let ts_ty =
                            ir_type_to_ts(ty, self.resolver, self.internal_classes, self.imports);
                        let ts_ty = self.place_ts(place, ty, ts_ty);
                        let _ = writeln!(out, "{pad}const $t{id}: {ts_ty} = {v_clean};");
                    } else {
                        let _ = writeln!(out, "{pad}const $t{id} = {v_clean};");
                    }
                } else {
                    let _ = writeln!(out, "{pad}$t{id} = {v_clean};");
                }
                if val_nn && !v.ends_with(" | null)") {
                    self.non_null.temps.insert(*id);
                } else {
                    self.non_null.temps.remove(id);
                }
            }
            IrStmt::AssignStackReg { reg, ty, value } => {
                let target_ty = self
                    .ir
                    .stack_regs
                    .get(reg)
                    .cloned()
                    .unwrap_or_else(|| ty.clone());
                let val_nn = self.expr_is_ts_non_null(value);
                let v = self.emit_contextual_expr(value, &target_ty)?;
                let v = self.place_value(&generics::Loc::Stack(self.method_key(), *reg), value, v);
                let v_clean = strip_outer_parens_safe(&v);
                let rname = stack_reg_name(*reg);
                let _ = writeln!(out, "{pad}{rname} = {v_clean};");
                if val_nn && !v.ends_with(" | null)") {
                    self.non_null.stacks.insert(*reg);
                } else {
                    self.non_null.stacks.remove(reg);
                }
            }
            IrStmt::ArrayStore {
                elem,
                array,
                index,
                value,
            } => {
                let arr_ty = IrType::Array(Box::new(elem.clone()));
                let elem_arg = self.elem_store_arg(array);
                if self.safe_accesses.store(st) && raw_array_store(elem) {
                    let a = self.emit_raw_array(array, &arr_ty)?;
                    let idx = self.emit_expr(index)?;
                    let val = self.emit_array_element(value, elem, true)?;
                    let val = self.alloc_with_arg(elem_arg.as_ref(), value, val);
                    let _ = writeln!(
                        out,
                        "{pad}{a}[{}] = {};",
                        strip_outer_parens_safe(&idx),
                        strip_outer_parens_safe(&val),
                    );
                    return Ok(());
                }
                let helper = array_put_helper(elem);
                self.imports.use_jvm_val(helper);
                let a = self.emit_expr_as_ir_type(array, &arr_ty)?;
                let idx = self.emit_expr(index)?;
                let val = self.emit_array_element(value, elem, false)?;
                let val = self.alloc_with_arg(elem_arg.as_ref(), value, val);
                let _ = writeln!(
                    out,
                    "{pad}{helper}({}, {}, {});",
                    strip_outer_parens_safe(&a),
                    strip_outer_parens_safe(&idx),
                    strip_outer_parens_safe(&val),
                );
            }
            IrStmt::PutStatic { field, value } => {
                let ft = parse_field_descriptor(&field.descriptor)?;
                let val_nn = self.expr_is_ts_non_null(value);
                let target = self.emit_static_field_ref(field);
                if ft == FieldType::Base(BaseType::Int)
                    && let IrExpr::BinOp { op, lhs, rhs, .. } = value
                    && matches!(lhs.as_ref(), IrExpr::GetStatic { field: f2, .. } if f2 == field)
                    && let Some(cop) = compound_bitwise_op(*op)
                {
                    let r = self.emit_operand_of(*op, rhs)?;
                    let _ = writeln!(out, "{pad}{target} {cop} {};", strip_outer_parens_safe(&r));
                    self.non_null.assigned_int_field(field, value);
                    return Ok(());
                }
                let v = self.emit_member_value(value, &ft, self.generics.signature_field(field))?;
                let arg = self
                    .generics
                    .field_annotation_arg(&field.owner, &field.name, &field.descriptor)
                    .cloned();
                let v = self.alloc_with_arg(arg.as_ref(), value, v);
                let v = if matches!(value, IrExpr::Null)
                    && self.wide_static_nulls.contains(&(st as *const IrStmt))
                    && let Some((owner, member)) = target.rsplit_once('.')
                {
                    format!("(null as (typeof {owner})[{}])", quote_ts_string(member))
                } else {
                    v
                };
                let v_clean = strip_outer_parens_safe(&v);
                let fkey = (
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                );
                let field_is_nn = self.non_null_sigs.non_null_fields.contains(&fkey);
                if field_is_nn && (!val_nn || v.ends_with(" | null)")) {
                    let _ = writeln!(out, "{pad}{target} = {}!;", wrap_for_postfix(v_clean));
                } else {
                    let _ = writeln!(out, "{pad}{target} = {v_clean};");
                }
                if val_nn && !v.ends_with(" | null)") {
                    self.non_null
                        .static_fields
                        .insert((field.owner.clone(), field.name.clone()));
                } else {
                    self.non_null
                        .static_fields
                        .remove(&(field.owner.clone(), field.name.clone()));
                }
                self.non_null.assigned_int_field(field, value);
            }
            IrStmt::PutField {
                field,
                receiver,
                value,
            } => {
                let ft = parse_field_descriptor(&field.descriptor)?;
                let val_nn = self.expr_is_ts_non_null(value);
                let recv = self.emit_receiver(receiver, &field.owner)?;
                let fname = self.resolve_field_ts_name(field);
                if ft == FieldType::Base(BaseType::Int)
                    && receiver.is_pure_atom()
                    && let IrExpr::BinOp { op, lhs, rhs, .. } = value
                    && matches!(
                        lhs.as_ref(),
                        IrExpr::GetField { field: f2, receiver: r2, .. }
                            if f2 == field && r2.as_ref() == receiver
                    )
                    && let Some(cop) = compound_bitwise_op(*op)
                {
                    let r = self.emit_operand_of(*op, rhs)?;
                    let _ = writeln!(
                        out,
                        "{pad}{recv}.{fname} {cop} {};",
                        strip_outer_parens_safe(&r)
                    );
                    return Ok(());
                }
                let owner = self.generics.variable_field_owner(field);
                let erased_owner = owner.filter(|owner| {
                    self.raw_iteration_receiver(receiver, owner, std::iter::once(value))
                });
                let bound = erased_owner.and_then(|owner| self.generics.raw_member_bound(owner));
                let v = self.emit_member_value(
                    value,
                    &ft,
                    bound
                        .as_ref()
                        .or_else(|| self.generics.signature_field(field)),
                )?;
                let v = if matches!(receiver, IrExpr::This(_))
                    && owner == Some(self.cf.this_class.as_str())
                {
                    self.emit_variable_member(value, &ft, v)
                } else {
                    v
                };
                let recv = if let Some(owner) = erased_owner {
                    self.imports.use_internal_type(owner);
                    format!("({recv} as {})", self.resolver.classes[owner].ts_name)
                } else {
                    recv
                };
                let arg = self
                    .generics
                    .field_annotation_arg(&field.owner, &field.name, &field.descriptor)
                    .cloned();
                let v = self.alloc_with_arg(arg.as_ref(), value, v);
                let v = if matches!(receiver, IrExpr::This(_))
                    && matches!(value, IrExpr::Null)
                    && self.wide_static_nulls.contains(&(st as *const IrStmt))
                {
                    let cls = &self.resolver.classes[&self.cf.this_class].ts_name;
                    let owner_ts = if self.generics.pairs.contains_key(&self.cf.this_class) {
                        format!("{cls}<First, Second>")
                    } else if self.generics.bound.contains_key(&self.cf.this_class) {
                        format!("{cls}<T>")
                    } else {
                        cls.clone()
                    };
                    format!("(null as {owner_ts}[{}])", quote_ts_string(&fname))
                } else {
                    v
                };
                let v_clean = strip_outer_parens_safe(&v);
                let fkey = (
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                );
                let field_is_nn = self.non_null_sigs.non_null_fields.contains(&fkey);
                if field_is_nn && (!val_nn || v.ends_with(" | null)")) {
                    let _ = writeln!(out, "{pad}{recv}.{fname} = {}!;", wrap_for_postfix(v_clean));
                } else {
                    let _ = writeln!(out, "{pad}{recv}.{fname} = {v_clean};");
                }
                if matches!(receiver, IrExpr::This(_)) {
                    if val_nn && !v.ends_with(" | null)") {
                        self.non_null.this_fields.insert(field.name.clone());
                    } else {
                        self.non_null.this_fields.remove(&field.name);
                    }
                    self.non_null
                        .this_nested_fields
                        .retain(|(f1, _)| f1 != &field.name);
                } else {
                    self.non_null
                        .this_nested_fields
                        .retain(|(_, f2)| f2 != &field.name);
                }
                self.non_null.assigned_int_field(field, value);
            }
            IrStmt::Expr(expr) => {
                // Omit no-op `super.<init>(java/lang/Object)` and bare discarded stack-reg pops
                if matches!(expr, IrExpr::StackReg(_, _)) {
                    return Ok(());
                }
                // A discarded static read can still initialize its class or read a volatile field.
                let initializes = |owner: &str| {
                    self.classes_with_clinit.contains(owner) && owner != self.cf.this_class
                };
                if expr.is_pure_atom()
                    || matches!(expr, IrExpr::Local(_, _))
                    || matches!(expr, IrExpr::GetStatic { field, .. }
                        if !initializes(&field.owner) && self.hierarchy.is_nonvolatile_field(field))
                {
                    return Ok(());
                }
                if let IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method,
                    receiver: Some(recv),
                    args,
                    ..
                } = expr
                    && method.name == "<init>"
                    && matches!(recv.as_ref(), IrExpr::This(_))
                    && !self.internal_classes.contains(&method.owner)
                    && (method.owner == "java/lang/Object" || args.is_empty())
                {
                    return Ok(());
                }
                let e = self.emit_expr(expr)?;
                // Strip redundant `(... ? 1 : 0)` and redundant outer parens on statement `await`
                let clean = if has_matching_outer_parens(&e) {
                    e.strip_prefix('(')
                        .and_then(|s| s.strip_suffix(" ? 1 : 0)"))
                        .unwrap_or(&e)
                } else {
                    &e
                };
                let clean = strip_outer_parens(clean);
                if clean.starts_with('{') {
                    let _ = writeln!(out, "{pad}({clean});");
                } else {
                    let _ = writeln!(out, "{pad}{clean};");
                }
            }
            IrStmt::MonitorEnter(obj) => {
                let e = self.emit_expr(obj)?;
                self.imports.use_jvm_val("ObjectOps");
                let args = if self.tracks_fiber {
                    format!("{e}, $fiber")
                } else {
                    e
                };
                if self.forced_sync() {
                    let _ = writeln!(
                        out,
                        "{pad}ObjectOps.detach(ObjectOps.monitorEnter({args}));"
                    );
                } else {
                    let wait = self.wrap_await("$wait".into());
                    let _ = writeln!(out, "{pad}{{");
                    let _ = writeln!(
                        out,
                        "{pad}    const $wait = ObjectOps.enterMonitor({args});"
                    );
                    let _ = writeln!(out, "{pad}    if ($wait) {{");
                    let _ = writeln!(out, "{pad}        {};", strip_outer_parens(&wait));
                    let _ = writeln!(out, "{pad}    }}");
                    let _ = writeln!(out, "{pad}}}");
                }
            }
            IrStmt::MonitorExit(obj) => {
                let e = self.emit_expr(obj)?;
                self.imports.use_jvm_val("ObjectOps");
                if self.tracks_fiber {
                    let _ = writeln!(out, "{pad}ObjectOps.monitorExit({e}, $fiber);");
                } else {
                    let _ = writeln!(out, "{pad}ObjectOps.monitorExit({e});");
                }
            }
        }
        Ok(())
    }

    /// The JVM promotes byte, short and char to int on the operand stack. Recover their
    /// declared type for comparisons when the producer still identifies it unambiguously.
    fn comparison_int_type(&self, operand: &IrExpr) -> BaseType {
        let descriptor = match operand {
            IrExpr::GetField { field, .. } | IrExpr::GetStatic { field, .. } => {
                field.descriptor.as_str()
            }
            IrExpr::Invoke { method, .. } => method
                .descriptor
                .rsplit_once(')')
                .map_or("", |(_, ret)| ret),
            IrExpr::ArrayLoad { elem, .. } => return array_int_type(elem),
            IrExpr::UnOp { op: UnOp::I2B, .. } => return BaseType::Byte,
            IrExpr::UnOp { op: UnOp::I2S, .. } => return BaseType::Short,
            IrExpr::UnOp { op: UnOp::I2C, .. } => return BaseType::Char,
            IrExpr::Local(lv, _) => {
                if let Some(&idx) = self.readonly_params.get(lv)
                    && let FieldType::Base(ty @ (BaseType::Byte | BaseType::Short | BaseType::Char)) =
                        self.ir.params[idx].field_type
                {
                    return ty;
                }
                return BaseType::Int;
            }
            _ => return BaseType::Int,
        };
        match descriptor {
            "B" => BaseType::Byte,
            "S" => BaseType::Short,
            "C" => BaseType::Char,
            _ => BaseType::Int,
        }
    }

    fn emit_int_compare_operand(&mut self, expr: &IrExpr, other: &IrExpr) -> Result<String> {
        // A constant compared with a masked value is itself a mask.
        if let IrExpr::IntConst(value) = expr
            && matches!(
                other,
                IrExpr::BinOp {
                    op: BinOp::IAnd | BinOp::IOr | BinOp::IXor,
                    ..
                }
            )
        {
            let mask = self.imports.int_mask(*value);
            // Java bitwise results are signed. An unsigned hexadecimal spelling is equivalent
            // inside a bitwise operation, but JavaScript comparisons do not truncate it.
            return Ok(if *value < 0 && mask.starts_with("0x") {
                format!("({mask} | 0)")
            } else {
                mask
            });
        }
        if matches!(expr, IrExpr::IntConst(_) | IrExpr::Ternary { .. }) {
            let ty = self.comparison_int_type(other);
            if ty != BaseType::Int {
                return self.emit_narrow_int(expr, ty);
            }
        }
        self.emit_expr(expr)
    }

    fn emit_cond(&mut self, cond: &IrCondition) -> Result<String> {
        match cond {
            // The variable first, as it would be written (`i < ids.length`, `x > 5`). The two
            // sides may trade places only when the one moving first reads nothing the other can
            // change: a constant, or a local no increment on the other side touches.
            IrCondition::IntCmp { op, lhs, rhs } if comparison_reads_backwards(lhs, rhs) => {
                let flipped = match op {
                    CmpOp::Lt => CmpOp::Gt,
                    CmpOp::Le => CmpOp::Ge,
                    CmpOp::Gt => CmpOp::Lt,
                    CmpOp::Ge => CmpOp::Le,
                    other => *other,
                };
                self.emit_cond(&IrCondition::IntCmp {
                    op: flipped,
                    lhs: rhs.clone(),
                    rhs: lhs.clone(),
                })
            }
            IrCondition::IntCmp { op, lhs, rhs } => {
                if let (IrExpr::IntConst(a), IrExpr::IntConst(b)) = (lhs, rhs) {
                    let res = match op {
                        CmpOp::Eq => a == b,
                        CmpOp::Ne => a != b,
                        CmpOp::Lt => a < b,
                        CmpOp::Ge => a >= b,
                        CmpOp::Gt => a > b,
                        CmpOp::Le => a <= b,
                    };
                    return Ok(if res {
                        "true".to_string()
                    } else {
                        "false".to_string()
                    });
                }
                // Native bigint comparisons: `longCompare(a, b) <op> 0` -> `a <op> b`
                if let (
                    IrExpr::BinOp {
                        op: BinOp::LCmp,
                        lhs: la,
                        rhs: lb,
                        ..
                    },
                    IrExpr::IntConst(0),
                ) = (lhs, rhs)
                {
                    let (l, r) = self.emit_long_compare(la, lb)?;
                    let sym = match op {
                        CmpOp::Eq => "===",
                        CmpOp::Ne => "!==",
                        CmpOp::Lt => "<",
                        CmpOp::Ge => ">=",
                        CmpOp::Gt => ">",
                        CmpOp::Le => "<=",
                    };
                    return Ok(format!("{l} {sym} {r}"));
                }
                if let (
                    IrExpr::IntConst(0),
                    IrExpr::BinOp {
                        op: BinOp::LCmp,
                        lhs: la,
                        rhs: lb,
                        ..
                    },
                ) = (lhs, rhs)
                {
                    let (l, r) = self.emit_long_compare(la, lb)?;
                    let sym = match op {
                        CmpOp::Eq => "===",
                        CmpOp::Ne => "!==",
                        CmpOp::Lt => ">",
                        CmpOp::Ge => "<=",
                        CmpOp::Gt => "<",
                        CmpOp::Le => ">=",
                    };
                    return Ok(format!("{l} {sym} {r}"));
                }
                // `floatCompareG(a, b) < 0` -> `a < b` (see `emit_float_compare`)
                if let (
                    IrExpr::BinOp {
                        op: cmp @ (BinOp::FCmpG | BinOp::FCmpL | BinOp::DCmpG | BinOp::DCmpL),
                        lhs: la,
                        rhs: lb,
                        ..
                    },
                    IrExpr::IntConst(0),
                ) = (lhs, rhs)
                {
                    return self.emit_float_compare(*cmp, *op, la, lb);
                }
                if let (
                    IrExpr::IntConst(0),
                    IrExpr::BinOp {
                        op: cmp @ (BinOp::FCmpG | BinOp::FCmpL | BinOp::DCmpG | BinOp::DCmpL),
                        lhs: la,
                        rhs: lb,
                        ..
                    },
                ) = (lhs, rhs)
                {
                    // `0 < cmp` is `cmp > 0`
                    let op = match op {
                        CmpOp::Lt => CmpOp::Gt,
                        CmpOp::Le => CmpOp::Ge,
                        CmpOp::Gt => CmpOp::Lt,
                        CmpOp::Ge => CmpOp::Le,
                        other => *other,
                    };
                    return self.emit_float_compare(*cmp, op, la, lb);
                }
                // Clean native boolean conditions: `(cond ? 1 : 0) !== 0` -> `cond`, `=== 0` -> `!cond`
                if matches!(op, CmpOp::Eq | CmpOp::Ne) && matches!(rhs, IrExpr::IntConst(0)) {
                    if let IrExpr::Ternary {
                        cond: inner_cond,
                        then_expr,
                        else_expr,
                        ..
                    } = lhs
                    {
                        if matches!(then_expr.as_ref(), IrExpr::IntConst(1))
                            && matches!(else_expr.as_ref(), IrExpr::IntConst(0))
                        {
                            return if *op == CmpOp::Ne {
                                self.emit_cond(inner_cond)
                            } else {
                                self.emit_cond(&inner_cond.as_ref().clone().invert())
                            };
                        }
                        if matches!(then_expr.as_ref(), IrExpr::IntConst(0))
                            && matches!(else_expr.as_ref(), IrExpr::IntConst(1))
                        {
                            return if *op == CmpOp::Ne {
                                self.emit_cond(&inner_cond.as_ref().clone().invert())
                            } else {
                                self.emit_cond(inner_cond)
                            };
                        }
                    }
                    if let Some(bool_expr) = self.try_emit_native_bool_expr(lhs)? {
                        return Ok(if *op == CmpOp::Ne {
                            bool_expr
                        } else {
                            negate_bool_ts(&bool_expr)
                        });
                    }
                }
                if matches!(op, CmpOp::Eq | CmpOp::Ne)
                    && matches!(lhs, IrExpr::IntConst(0))
                    && let Some(bool_expr) = self.try_emit_native_bool_expr(rhs)?
                {
                    return Ok(if *op == CmpOp::Ne {
                        bool_expr
                    } else {
                        negate_bool_ts(&bool_expr)
                    });
                }
                if matches!(op, CmpOp::Eq | CmpOp::Ne)
                    && matches!(rhs, IrExpr::IntConst(1))
                    && let Some(bool_expr) = self.try_emit_native_bool_expr(lhs)?
                {
                    return Ok(if *op == CmpOp::Eq {
                        bool_expr
                    } else {
                        negate_bool_ts(&bool_expr)
                    });
                }
                if matches!(op, CmpOp::Eq | CmpOp::Ne)
                    && matches!(lhs, IrExpr::IntConst(1))
                    && let Some(bool_expr) = self.try_emit_native_bool_expr(rhs)?
                {
                    return Ok(if *op == CmpOp::Eq {
                        bool_expr
                    } else {
                        negate_bool_ts(&bool_expr)
                    });
                }
                if matches!(op, CmpOp::Eq | CmpOp::Ne)
                    && let Some(lb) = self.try_emit_native_bool_expr(lhs)?
                    && let Some(rb) = self.try_emit_native_bool_expr(rhs)?
                {
                    let l_s = if lb.contains(' ') {
                        format!("({lb})")
                    } else {
                        lb
                    };
                    let r_s = if rb.contains(' ') {
                        format!("({rb})")
                    } else {
                        rb
                    };
                    let sym = if *op == CmpOp::Eq { "===" } else { "!==" };
                    return Ok(format!("{l_s} {sym} {r_s}"));
                }
                let mut l = self.emit_int_compare_operand(lhs, rhs)?;
                let mut r = self.emit_int_compare_operand(rhs, lhs)?;
                if matches!(op, CmpOp::Eq | CmpOp::Ne) {
                    if self.non_null.field_excludes_literal(lhs, rhs)
                        || self.non_null.array_length_excludes_literal(lhs, rhs)
                    {
                        l = format!("({l} as number)");
                    } else if self.non_null.field_excludes_literal(rhs, lhs)
                        || self.non_null.array_length_excludes_literal(rhs, lhs)
                    {
                        r = format!("({r} as number)");
                    } else if let (IrExpr::Local(lv, _), IrExpr::IntConst(cv)) = (lhs, rhs)
                        && !self.native_bool_locals.contains(lv)
                        && self
                            .non_null
                            .narrowed_int_locals
                            .get(lv)
                            .is_some_and(|known| !known.contains(cv))
                    {
                        l = format!("({l} as number)");
                    } else if let (IrExpr::IntConst(cv), IrExpr::Local(lv, _)) = (lhs, rhs)
                        && !self.native_bool_locals.contains(lv)
                        && self
                            .non_null
                            .narrowed_int_locals
                            .get(lv)
                            .is_some_and(|known| !known.contains(cv))
                    {
                        r = format!("({r} as number)");
                    }
                }
                let sym = match op {
                    CmpOp::Eq => "===",
                    CmpOp::Ne => "!==",
                    CmpOp::Lt => "<",
                    CmpOp::Ge => ">=",
                    CmpOp::Gt => ">",
                    CmpOp::Le => "<=",
                };
                Ok(format!("{l} {sym} {r}"))
            }
            IrCondition::RefCmp { eq, lhs, rhs } => {
                if matches!(lhs, IrExpr::Null) || matches!(rhs, IrExpr::Null) {
                    let expr = if matches!(lhs, IrExpr::Null) {
                        rhs
                    } else {
                        lhs
                    };
                    if matches!(expr, IrExpr::Null) {
                        return Ok(if *eq { "true" } else { "false" }.to_string());
                    }
                    self.note_known_null_use(expr);
                    let e = self.emit_expr(expr)?;
                    let sym = if *eq { "===" } else { "!==" };
                    let widen = self.expr_is_ts_non_null(expr)
                        || matches!(expr, IrExpr::Local(lv, _) if self.non_null.null_locals.contains(lv));
                    return Ok(if widen {
                        format!("({e} as unknown) {sym} null")
                    } else {
                        format!("{e} {sym} null")
                    });
                }
                let mut l = self.emit_expr(lhs)?;
                let mut r = self.emit_expr(rhs)?;
                // Comparing polymorphic `this` against a concrete subclass field (e.g. `Player === this`
                // inside `PathingEntity`), or comparing two Java reference types that are unrelated in
                // the class hierarchy (e.g. an interface against an abstract class), triggers TS2367
                // and narrows operands to `never` unless one side is widened to `unknown`.
                let unrelated_refs =
                    match (self.actual_ts_ir_type(lhs), self.actual_ts_ir_type(rhs)) {
                        (IrType::Ref(lc), IrType::Ref(rc))
                            if lc != rc && lc != "java/lang/Object" && rc != "java/lang/Object" =>
                        {
                            !self.hierarchy.is_subclass(&lc, &rc)
                                && !self.hierarchy.is_subclass(&rc, &lc)
                        }
                        (IrType::Ref(c), IrType::Array(_)) | (IrType::Array(_), IrType::Ref(c))
                            if c != "java/lang/Object" =>
                        {
                            true
                        }
                        _ => false,
                    };
                if matches!(lhs, IrExpr::This(_)) && !matches!(rhs, IrExpr::This(_) | IrExpr::Null)
                {
                    l = "(this as unknown)".to_string();
                } else if matches!(rhs, IrExpr::This(_))
                    && !matches!(lhs, IrExpr::This(_) | IrExpr::Null)
                {
                    r = "(this as unknown)".to_string();
                } else if unrelated_refs {
                    l = format!("({l} as unknown)");
                }
                let sym = if *eq { "===" } else { "!==" };
                Ok(format!("{l} {sym} {r}"))
            }
            IrCondition::IsNull { is_null, expr } => {
                if matches!(expr, IrExpr::Null) {
                    return Ok(if *is_null {
                        "true".to_string()
                    } else {
                        "false".to_string()
                    });
                }
                self.note_known_null_use(expr);
                let e = self.emit_expr(expr)?;
                let sym = if *is_null { "===" } else { "!==" };
                // Widen when TypeScript already narrows `expr` to non-null (or literal `null`) so
                // an obfuscator's dead null-check branch does not narrow `expr` to `never`.
                let widen = self.expr_is_ts_non_null(expr)
                    || matches!(expr, IrExpr::Local(lv, _) if self.non_null.null_locals.contains(lv));
                if widen {
                    Ok(format!("({e} as unknown) {sym} null"))
                } else {
                    Ok(format!("{e} {sym} null"))
                }
            }
            IrCondition::And(a, b) => {
                let sa = self.emit_cond(a)?;
                if sa == "false" {
                    // `b` never runs, and a proven-null receiver in it would not type-check
                    // (`null!.f` is `never`).
                    return Ok(sa);
                }
                let saved = self.non_null.clone();
                self.non_null.apply_cond_facts(a, true);
                let sb = self.emit_cond(b)?;
                self.non_null = saved;
                let la = if matches!(a.as_ref(), IrCondition::Or(_, _)) {
                    format!("({sa})")
                } else {
                    sa
                };
                let rb = if matches!(b.as_ref(), IrCondition::Or(_, _)) {
                    format!("({sb})")
                } else {
                    sb
                };
                Ok(format!("{la} && {rb}"))
            }
            IrCondition::Or(a, b) => {
                let sa = self.emit_cond(a)?;
                if sa == "true" {
                    // `b` never runs (as for `false && b`).
                    return Ok(sa);
                }
                let saved = self.non_null.clone();
                self.non_null.apply_cond_facts(a, false);
                let sb = self.emit_cond(b)?;
                self.non_null = saved;
                Ok(format!("{sa} || {sb}"))
            }
        }
    }

    fn emit_expr(&mut self, expr: &IrExpr) -> Result<String> {
        match expr {
            IrExpr::Null => Ok("null".to_string()),
            IrExpr::IntConst(v) => Ok(self.imports.int_literal(*v, BaseType::Int)),
            IrExpr::LongConst(v) => Ok(self.imports.long_literal(*v)),
            IrExpr::FloatConst(v) => Ok(self.imports.float_literal(*v)),
            IrExpr::DoubleConst(v) => Ok(self.imports.double_literal(*v)),
            IrExpr::StringConst(s) => Ok(quote_ts_string(s)),
            IrExpr::ClassConst(cls) => {
                self.imports.use_jdk_val("java/lang/Class");
                Ok(format!(
                    "{}.literal({})",
                    self.imports.jdk_value_symbol("java/lang/Class"),
                    quote_ts_string(&cls.replace('/', "."))
                ))
            }
            IrExpr::This(_) => Ok("this".to_string()),
            IrExpr::Local(lv, _) => {
                let name = self.local_name(*lv);
                if self.native_bool_locals.contains(lv) {
                    Ok(format!("({name} ? 1 : 0)"))
                } else {
                    Ok(name)
                }
            }
            IrExpr::Temp(id, _) => Ok(format!("$t{id}")),
            IrExpr::StackReg(reg, _) => Ok(self
                .stack_reg_alias
                .get(reg)
                .cloned()
                .unwrap_or_else(|| stack_reg_name(*reg))),

            IrExpr::BinOp {
                op: BinOp::IAdd | BinOp::ISub,
                ..
            } => self.emit_int_sum(expr, true),
            IrExpr::BinOp { op, lhs, rhs, .. } => {
                // `x ^ -1` is `~x`.
                if matches!(op, BinOp::IXor | BinOp::LXor) {
                    let minus_one =
                        |e: &IrExpr| matches!(e, IrExpr::IntConst(-1) | IrExpr::LongConst(-1));
                    let x = if minus_one(rhs) {
                        Some(lhs)
                    } else if minus_one(lhs) {
                        Some(rhs)
                    } else {
                        None
                    };
                    if let Some(x) = x {
                        let v = self.emit_operand_of(*op, x)?;
                        return Ok(format!("~{}", wrap_operand(&v)));
                    }
                }
                // A constant reads best as the mask on the right (`value & 0x7f`); constants have
                // no effects, so evaluating it second changes nothing.
                let (lhs, rhs) = if matches!(
                    op,
                    BinOp::IAnd | BinOp::IOr | BinOp::IXor | BinOp::LAnd | BinOp::LOr | BinOp::LXor
                ) && matches!(
                    lhs.as_ref(),
                    IrExpr::IntConst(_) | IrExpr::LongConst(_)
                ) && !matches!(
                    rhs.as_ref(),
                    IrExpr::IntConst(_) | IrExpr::LongConst(_)
                ) {
                    (rhs, lhs)
                } else {
                    (lhs, rhs)
                };
                let l = self.emit_operand_of(*op, lhs)?;
                let r = self.emit_operand_of(*op, rhs)?;
                Ok(self.emit_binop(*op, &l, &r))
            }
            IrExpr::UnOp {
                op: UnOp::L2I,
                operand,
                ..
            } if long_narrows(operand) => self.emit_long_as_int(operand),
            IrExpr::UnOp { op, operand, .. } => {
                if *op == UnOp::I2L
                    && let IrExpr::IntConst(v) = operand.as_ref()
                {
                    return Ok(self.imports.long_literal(i64::from(*v)));
                }
                let v = self.emit_expr(operand)?;
                Ok(self.emit_unop(*op, &v))
            }
            IrExpr::ArrayLoad { elem, array, index } => {
                let arr_ty = IrType::Array(Box::new(elem.clone()));
                if self.safe_accesses.load(expr) && raw_array_load(elem) {
                    let a = self.emit_raw_array(array, &arr_ty)?;
                    let idx = self.emit_expr(index)?;
                    return Ok(format!("{a}[{}]", strip_outer_parens_safe(&idx)));
                }
                let helper = array_at_helper(elem);
                self.imports.use_jvm_val(helper);
                let a = self.emit_expr_as_ir_type(array, &arr_ty)?;
                let idx = self.emit_expr(index)?;
                Ok(format!("{helper}({a}, {idx})"))
            }
            IrExpr::ArrayLength(arr) => {
                let a = self.emit_expr(arr)?;
                let narrowed_null = matches!(&**arr, IrExpr::Local(lv, _) if self.non_null.null_locals.contains(lv));
                if !narrowed_null && matches!(self.actual_ts_ir_type(arr), IrType::Array(_)) {
                    if self.expr_is_ts_non_null(arr) {
                        Ok(format!("{}.length", wrap_for_postfix(&a)))
                    } else {
                        Ok(format!("{}!.length", wrap_for_postfix(&a)))
                    }
                } else {
                    Ok(format!("({a} as unknown as ArrayLike<unknown>).length"))
                }
            }
            IrExpr::GetStatic { field, .. } => {
                let ft = parse_field_descriptor(&field.descriptor)?;
                let access = self.emit_static_field_ref(field);
                if ft == FieldType::Base(BaseType::Boolean) {
                    Ok(format!("({access} ? 1 : 0)"))
                } else {
                    Ok(access)
                }
            }
            IrExpr::GetField {
                field, receiver, ..
            } => {
                let ft = parse_field_descriptor(&field.descriptor)?;
                let recv = self.emit_receiver(receiver, &field.owner)?;
                let fname = self.resolve_field_ts_name(field);
                let access = format!("{recv}.{fname}");
                if ft == FieldType::Base(BaseType::Boolean) {
                    Ok(format!("({access} ? 1 : 0)"))
                } else {
                    Ok(access)
                }
            }
            IrExpr::Alloc(cls) => {
                if self.internal_classes.contains(cls) {
                    self.imports.use_internal_val(cls);
                    let ts_cls = &self.resolver.classes[cls].ts_name;
                    Ok(format!("new {ts_cls}()"))
                } else if cls == "java/lang/Object" {
                    Ok("({} as unknown)".to_string())
                } else {
                    self.imports.use_jdk_val(cls);
                    let sym = self.imports.jdk_value_symbol(cls);
                    Ok(format!("(Object.create({sym}.prototype) as {sym})"))
                }
            }
            IrExpr::NewExternal {
                class,
                ctor_desc,
                args,
            } => self.emit_new_external(class, ctor_desc, args),
            IrExpr::NewObject {
                class,
                ctor_desc,
                args,
            } => self.emit_new_object(class, ctor_desc, args),
            IrExpr::NewArray { elem, length } => {
                let len = self.emit_expr(length)?;
                Ok(self.emit_new_array(elem, strip_outer_parens_safe(&len)))
            }
            IrExpr::ArrayInit { elem, elements } => {
                let literal = self.emit_array_init(elem, elements)?;
                let strings = matches!(elem, ArrayElemType::Ref(c) if c == "java/lang/String")
                    && elements
                        .iter()
                        .all(|el| matches!(el, IrExpr::StringConst(_)));
                if matches!(elem, ArrayElemType::Ref(_) | ArrayElemType::Array(_)) && !strings {
                    let ty = ir_type_to_ts(
                        &elem.to_ir_type(),
                        self.resolver,
                        self.internal_classes,
                        self.imports,
                    );
                    Ok(format!("({literal} as Array<{ty}>)"))
                } else {
                    Ok(literal)
                }
            }
            IrExpr::MultiANewArray { elem, dims } => {
                if dims.len() == 1 {
                    let len = self.emit_expr(&dims[0])?;
                    let len = strip_outer_parens_safe(&len);
                    Ok(emit_new_array_static(
                        elem,
                        len,
                        self.resolver,
                        self.internal_classes,
                        self.imports,
                    ))
                } else {
                    self.imports.use_jvm_val("MultiArrayLeafKind");
                    self.imports.use_jvm_val("newMultiArray");
                    let mut dim_strs = Vec::with_capacity(dims.len());
                    for d in dims {
                        let s = self.emit_expr(d)?;
                        dim_strs.push(strip_outer_parens_safe(&s).to_string());
                    }
                    let leaf_variant = multi_array_leaf_variant(elem, dims.len());
                    let full_ts = ir_type_to_ts(
                        &IrType::Array(Box::new(elem.clone())),
                        self.resolver,
                        self.internal_classes,
                        self.imports,
                    );
                    let nn_ts = full_ts.strip_suffix(" | null").unwrap_or(&full_ts);
                    Ok(format!(
                        "newMultiArray<{nn_ts}>([{}], MultiArrayLeafKind.{leaf_variant})",
                        dim_strs.join(", ")
                    ))
                }
            }
            cast @ IrExpr::CheckCast { expr, target } => {
                if matches!(expr.as_ref(), IrExpr::Null) {
                    return Ok("null".to_string());
                }
                let e = self.emit_expr(expr)?;
                let src = self.actual_ts_ir_type(expr);
                if self.is_ir_assignable(&src, target) {
                    return Ok(e);
                }
                let ts_ty =
                    ir_type_to_ts(target, self.resolver, self.internal_classes, self.imports);
                let nested = match target {
                    IrType::Ref(class) if generics::jdk_collection(class).is_some() => {
                        self.generics.nested_expr_argument(&self.method_key(), cast)
                    }
                    _ => None,
                };
                let ts_ty = generic_ts(
                    ts_ty,
                    target,
                    nested,
                    self.generics,
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                );
                // Already checked (an earlier cast or `instanceof` of the same value): no check.
                if self.safe_accesses.known_cast(cast) {
                    return Ok(self.ts_cast(&e, &src, target, &ts_ty));
                }
                match target {
                    IrType::Array(elem) => {
                        if let Some(ctor) = primitive_array_ctor(elem) {
                            self.imports.use_jvm_val("checkCast");
                            Ok(format!("checkCast({e}, {ctor})"))
                        } else {
                            Ok(self.ts_cast(&e, &src, target, &ts_ty))
                        }
                    }
                    IrType::Ref(cls) if cls == "java/lang/Object" => Ok(e),
                    IrType::Ref(cls) if cls == "java/lang/String" => {
                        self.imports.use_jvm_val("checkCastString");
                        Ok(format!("checkCastString({e})"))
                    }
                    IrType::Ref(cls) if self.is_runtime_interface(cls) => {
                        // Internal interfaces carry a runtime token (see `checked_interfaces`).
                        self.imports.use_jvm_val("checkCastInterface");
                        let iface_ts = if self.internal_classes.contains(cls) {
                            self.imports.use_internal_val(cls);
                            self.resolver.classes[cls].ts_name.clone()
                        } else {
                            self.imports.use_jdk_val(cls);
                            self.imports.jdk_symbol(cls)
                        };
                        let ty = if cls == COMPARABLE {
                            format!("{iface_ts}.Value<unknown>")
                        } else {
                            iface_ts.clone()
                        };
                        Ok(format!("checkCastInterface<{ty}>({e}, {iface_ts})"))
                    }
                    IrType::Ref(cls) if !is_jdk_interface(cls) => {
                        self.imports.use_jvm_val("checkCast");
                        let ctor = if self.internal_classes.contains(cls) {
                            self.imports.use_internal_val(cls);
                            self.resolver.classes[cls].ts_name.clone()
                        } else {
                            self.imports.use_jdk_val(cls);
                            self.imports.jdk_symbol(cls)
                        };
                        // On an erased pair, inferring checkCast's result from the generic
                        // constructor alone can give its writable components type never.
                        if nested.is_some() {
                            let concrete = ts_ty.trim_end_matches(" | null");
                            Ok(format!("checkCast<{concrete}>({e}, {ctor})"))
                        } else if self.generics.pairs.contains_key(cls) {
                            Ok(format!("checkCast<{ctor}>({e}, {ctor})"))
                        } else {
                            Ok(format!("checkCast({e}, {ctor})"))
                        }
                    }
                    _ => Ok(self.ts_cast(&e, &src, target, &ts_ty)),
                }
            }
            IrExpr::InstanceOf { expr, target } => {
                let e = self.emit_expr(expr)?;
                match target {
                    IrType::Ref(cls) if cls == "java/lang/String" => {
                        Ok(format!("(typeof ({e}) === 'string' ? 1 : 0)"))
                    }
                    // every non-null reference is an Object (its TypeScript type is `unknown`,
                    // no value to test against)
                    IrType::Ref(cls) if cls == "java/lang/Object" => {
                        Ok(format!("(({e}) !== null ? 1 : 0)"))
                    }
                    IrType::Array(elem) => match primitive_array_ctor(elem) {
                        Some(ctor) => Ok(format!("(({e}) instanceof {ctor} ? 1 : 0)")),
                        None => Ok(format!("(Array.isArray({e}) ? 1 : 0)")),
                    },
                    // Internal interfaces carry a `Symbol.hasInstance` token, so plain
                    // `instanceof` works for them as well as for classes.
                    IrType::Ref(cls)
                        if self.is_runtime_interface(cls) || !is_jdk_interface(cls) =>
                    {
                        let ctor = if self.internal_classes.contains(cls) {
                            self.imports.use_internal_val(cls);
                            self.resolver.classes[cls].ts_name.clone()
                        } else {
                            self.imports.use_jdk_val(cls);
                            self.imports.jdk_symbol(cls)
                        };
                        Ok(format!("(({e}) instanceof {ctor} ? 1 : 0)"))
                    }
                    _ => Ok(format!("(({e}) !== null ? 1 : 0)")),
                }
            }
            IrExpr::Invoke {
                kind,
                method,
                receiver,
                args,
                ..
            } => self.emit_invoke(*kind, method, receiver.as_deref(), args),
            IrExpr::StringConcat(parts) => self.emit_string_concat(parts),
            IrExpr::PostIncField {
                receiver,
                field,
                delta,
            } => {
                let recv = self.emit_receiver(receiver, &field.owner)?;
                let fname = self.resolve_field_ts_name(field);
                let op = if *delta > 0 { "++" } else { "--" };
                Ok(format!("{recv}.{fname}{op}"))
            }
            IrExpr::PostIncStatic { field, delta } => {
                let op = if *delta > 0 { "++" } else { "--" };
                let raw = self.emit_static_field_ref(field);
                Ok(format!("{raw}{op}"))
            }
            IrExpr::PostIncLocal { var, delta } => {
                let name = self.local_name(*var);
                let op = if *delta > 0 { "++" } else { "--" };
                Ok(format!("{name}{op}"))
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => self.emit_ternary(cond, then_expr, else_expr, Self::emit_expr),
        }
    }

    fn emit_ternary(
        &mut self,
        cond: &IrCondition,
        then_expr: &IrExpr,
        else_expr: &IrExpr,
        emit_arm: impl Fn(&mut Self, &IrExpr) -> Result<String>,
    ) -> Result<String> {
        let c = self.emit_cond(cond)?;
        let saved = self.non_null.clone();
        self.non_null.apply_cond_facts(cond, true);
        let t = emit_arm(self, then_expr)?;
        self.non_null = saved.clone();
        self.non_null.apply_cond_facts(cond, false);
        let e = emit_arm(self, else_expr)?;
        self.non_null = saved;
        Ok(format!("({c} ? {t} : {e})"))
    }

    fn emit_string_concat(&mut self, parts: &[IrExpr]) -> Result<String> {
        if parts.is_empty() {
            return Ok("''".to_string());
        }
        let mut rendered = Vec::with_capacity(parts.len());
        let mut has_guaranteed_str = false;
        for (i, p) in parts.iter().enumerate() {
            let raw = self.emit_expr(p)?;
            let is_str_lit = matches!(p, IrExpr::StringConst(_));
            let ty = self.actual_ts_ir_type(p);
            let is_unknown_ts = matches!(ty, IrType::Null)
                || matches!(&ty, IrType::Ref(c) if c == "java/lang/Object");

            if is_str_lit {
                has_guaranteed_str = true;
                rendered.push(raw);
            } else if i == 0 {
                // If the first part is not a non-null string literal (e.g. `string | null`,
                // `JObject`, `number`, etc.), wrap with `String(...)` so the entire `+` chain
                // has a guaranteed `string` accumulator in strict TypeScript.
                has_guaranteed_str = true;
                rendered.push(format!("String({raw})"));
            } else if is_unknown_ts || !has_guaranteed_str {
                has_guaranteed_str = true;
                rendered.push(format!("String({raw})"));
            } else {
                rendered.push(wrap_concat_part(p, raw));
            }
        }
        Ok(rendered.join(" + "))
    }

    fn try_emit_native_bool_expr(&mut self, expr: &IrExpr) -> Result<Option<String>> {
        match expr {
            IrExpr::Local(lv, _) if self.native_bool_locals.contains(lv) => {
                return Ok(Some(self.local_name(*lv)));
            }
            IrExpr::BinOp {
                op: BinOp::IXor,
                lhs,
                rhs,
                ..
            } => {
                if matches!(rhs.as_ref(), IrExpr::IntConst(1))
                    && let Some(inner) = self.try_emit_native_bool_expr(lhs)?
                {
                    return Ok(Some(negate_bool_ts(&inner)));
                }
                if matches!(lhs.as_ref(), IrExpr::IntConst(1))
                    && let Some(inner) = self.try_emit_native_bool_expr(rhs)?
                {
                    return Ok(Some(negate_bool_ts(&inner)));
                }
            }
            IrExpr::GetField {
                field, receiver, ..
            } => {
                let ft = parse_field_descriptor(&field.descriptor)?;
                if ft == FieldType::Base(BaseType::Boolean) {
                    let recv = self.emit_receiver(receiver, &field.owner)?;
                    let fname = self.resolve_field_ts_name(field);
                    return Ok(Some(format!("{recv}.{fname}")));
                }
            }
            IrExpr::GetStatic { field, .. } => {
                let ft = parse_field_descriptor(&field.descriptor)?;
                if ft == FieldType::Base(BaseType::Boolean) {
                    let access = self.emit_static_field_ref(field);
                    return Ok(Some(access));
                }
            }
            IrExpr::Invoke {
                kind,
                method,
                receiver,
                args,
                ..
            } => {
                let md = parse_method_descriptor(&method.descriptor)?;
                if md.ret == ReturnType::Type(FieldType::Base(BaseType::Boolean)) {
                    let raw = self.emit_invoke(*kind, method, receiver.as_deref(), args)?;
                    if has_matching_outer_parens(&raw)
                        && let Some(inner) = raw
                            .strip_prefix('(')
                            .and_then(|s| s.strip_suffix(" ? 1 : 0)"))
                    {
                        return Ok(Some(inner.to_string()));
                    }
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                if matches!(then_expr.as_ref(), IrExpr::IntConst(1))
                    && matches!(else_expr.as_ref(), IrExpr::IntConst(0))
                {
                    return Ok(Some(self.emit_cond(cond)?));
                }
                if matches!(then_expr.as_ref(), IrExpr::IntConst(0))
                    && matches!(else_expr.as_ref(), IrExpr::IntConst(1))
                {
                    return Ok(Some(self.emit_cond(&cond.as_ref().clone().invert())?));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn emit_new_object(&mut self, class: &str, ctor_desc: &str, args: &[IrExpr]) -> Result<String> {
        if !self.internal_classes.contains(class) {
            return self.emit_new_external(class, ctor_desc, args);
        }
        let md = parse_method_descriptor(ctor_desc)?;
        let ctor_mkey = (
            class.to_string(),
            "<init>".to_string(),
            ctor_desc.to_string(),
        );
        let callee_nn_params = self.non_null_sigs.non_null_params.get(&ctor_mkey);
        let callee_dropped = self.dropped_params.get(&ctor_mkey);
        let signature_args = self.generics.signature_members.methods.get(&ctor_mkey);
        let mut arg_strs = Vec::with_capacity(args.len());
        for (idx, (a, ft)) in args.iter().zip(md.params.iter()).enumerate() {
            if callee_dropped.is_some_and(|s| s.contains(&idx)) {
                continue;
            }
            let operand = signature_args.and_then(|s| s.params[idx].as_ref());
            let bound = self
                .generics
                .signature_members
                .variable_params
                .get(&ctor_mkey)
                .filter(|params| params.contains(&idx))
                .and_then(|_| self.generics.raw_member_bound(class));
            let raw = self.emit_member_value(a, ft, operand.or(bound.as_ref()))?;
            let clean = strip_outer_parens_safe(&raw);
            let needs_nn = callee_nn_params.is_some_and(|set| set.contains(&idx));
            if needs_nn && (!self.expr_is_ts_non_null(a) || raw.ends_with(" | null)")) {
                arg_strs.push(format!("{}!", wrap_for_postfix(clean)));
            } else {
                arg_strs.push(clean.to_string());
            }
        }
        self.imports.use_internal_val(class);
        let ts_cls = self.resolver.classes[class].ts_name.clone();
        // JVM new initializes the class before evaluating constructor arguments. For literals
        // and local loads, entering the emitted constructor is already early enough.
        if class != self.cf.this_class
            && self.classes_with_clinit.contains(class)
            && args.iter().any(|a| {
                !a.is_pure_atom() && !matches!(a, IrExpr::Local(..) | IrExpr::StackReg(..))
            })
            && let Some(first) = arg_strs.first_mut()
        {
            self.imports.use_jvm_val("initializeClass");
            *first = format!("(initializeClass({ts_cls}), {first})");
        }
        let args_joined = arg_strs.join(", ");
        let is_native = self
            .ctor_plans
            .get(class)
            .is_some_and(|p| p.supports_native_ctor(ctor_desc));
        if is_native {
            return Ok(format!("new {ts_cls}({args_joined})"));
        }

        let rm = self.resolver.resolve_method(class, "<init>", ctor_desc);
        let init_name = rm.map(|r| r.ts_name.as_str()).unwrap_or("$init_0");
        let factory_name = ctor_factory_name(init_name);
        let is_async = self.async_methods.contains(&(
            class.to_string(),
            "<init>".to_string(),
            ctor_desc.to_string(),
        ));
        if is_async {
            Ok(self.wrap_await(format!("{ts_cls}.{factory_name}({args_joined})")))
        } else {
            Ok(format!("{ts_cls}.{factory_name}({args_joined})"))
        }
    }

    /// Whether this method is kept synchronous by a `sync` row.
    fn forced_sync(&self) -> bool {
        let key = (
            self.cf.this_class.clone(),
            self.method.name.clone(),
            self.method.descriptor.clone(),
        );
        self.maybe_async.sync.contains(&key) && !self.async_methods.contains(&key)
    }

    /// Emit a JVM blocking point using the calling convention of the enclosing method.
    fn wrap_await(&mut self, expr: String) -> String {
        if self.conditional_body {
            self.imports.use_jvm_val("suspendOn");
            return format!("(yield* suspendOn({expr}))");
        }
        // A `sync` method does not wait: the call (only ever a statement there) runs on its own.
        if self.forced_sync() {
            self.imports.use_jvm_val("ObjectOps");
            return format!("ObjectOps.detach({expr})");
        }
        if self.tracks_fiber {
            self.imports.use_jvm_val("ObjectOps");
            format!("ObjectOps.useFiber($fiber, await {expr})")
        } else {
            format!("(await {expr})")
        }
    }

    fn emit_new_external(
        &mut self,
        class: &str,
        ctor_desc: &str,
        args: &[IrExpr],
    ) -> Result<String> {
        let md = parse_method_descriptor(ctor_desc)?;
        let mut arg_strs = Vec::with_capacity(args.len());
        for (a, ft) in args.iter().zip(md.params.iter()) {
            let s = self.emit_expr_as_field_type(a, ft)?;
            arg_strs.push(strip_outer_parens_safe(&s).to_string());
        }

        if class == "java/lang/String" {
            self.imports.use_jvm_val("StringOps");
            let helper = match ctor_desc {
                "([B)V" => "fromBytes",
                "([BII)V" => "fromBytesRange",
                "([BIILjava/lang/String;)V" => "fromBytesRangeCharset",
                "([BLjava/lang/String;)V" => "fromBytesCharset",
                "([C)V" => "fromChars",
                "([CII)V" => "fromCharsRange",
                "()V" => "empty",
                "(Ljava/lang/String;)V" => "fromString",
                _ => "fromAny",
            };
            return Ok(format!("StringOps.{helper}({})", arg_strs.join(", ")));
        }

        if class == "java/lang/Object" {
            return Ok("({} as unknown)".to_string());
        }

        if class == "java/net/Socket" {
            self.imports.use_jdk_val(class);
            return Ok(self.wrap_await(format!("Socket.open({})", arg_strs.join(", "))));
        }

        self.imports.use_jdk_val(class);
        let sym = self.imports.jdk_value_symbol(class);
        Ok(format!("new {sym}({})", arg_strs.join(", ")))
    }

    /// A native address or address offset (`long`) as a JS number, for `sun.misc.Unsafe`:
    /// sums of address locals, constants and widened ints stay numbers (see address_locals.rs).
    fn emit_address_number(&mut self, e: &IrExpr) -> Result<String> {
        let operand = |s: String| -> String {
            let s = strip_outer_parens_safe(&s).to_string();
            if is_primary_ts(&s) {
                s
            } else {
                format!("({s})")
            }
        };
        match e {
            IrExpr::LongConst(v) if v.unsigned_abs() <= 1 << 53 => {
                Ok(self.imports.double_literal(*v as f64))
            }
            IrExpr::UnOp {
                op: UnOp::I2L,
                operand: x,
                ..
            } => Ok(operand(self.emit_expr(x)?)),
            IrExpr::Local(lv, _) if self.address_locals.contains(lv) => Ok(self.local_name(*lv)),
            IrExpr::BinOp {
                op: op @ (BinOp::LAdd | BinOp::LSub),
                lhs,
                rhs,
                ..
            } => {
                let l = operand(self.emit_address_number(lhs)?);
                let r = operand(self.emit_address_number(rhs)?);
                let sign = if *op == BinOp::LAdd { "+" } else { "-" };
                // Left-associative: a sum on the left needs no parentheses of its own.
                let l = match lhs.as_ref() {
                    IrExpr::BinOp {
                        op: BinOp::LAdd | BinOp::LSub,
                        ..
                    } => strip_outer_parens_safe(&l).to_string(),
                    _ => l,
                };
                Ok(format!("({l} {sign} {r})"))
            }
            _ => {
                let v = self.emit_expr(e)?;
                Ok(format!("Number({})", strip_outer_parens_safe(&v)))
            }
        }
    }

    /// The operands of a `long` comparison. An address local compares as a number.
    fn emit_long_compare(&mut self, a: &IrExpr, b: &IrExpr) -> Result<(String, String)> {
        let address =
            |e: &IrExpr| matches!(e, IrExpr::Local(lv, _) if self.address_locals.contains(lv));
        if address(a) || address(b) {
            return Ok((self.emit_address_number(a)?, self.emit_address_number(b)?));
        }
        Ok((self.emit_expr(a)?, self.emit_expr(b)?))
    }

    /// A freshly constructed comparator and a compatible JVM array can sort through
    /// the bridge's typed delegate. The original erased entry remains callable.
    fn typed_sort(&mut self, args: &[IrExpr]) -> Result<Option<String>> {
        let [array, comparator @ IrExpr::NewObject { class, .. }] = args else {
            return Ok(None);
        };
        let Some(method) = self.generics.comparator_delegate(class) else {
            return Ok(None);
        };
        let descriptor = parse_method_descriptor(&method.descriptor)?;
        let Some(FieldType::Object(operand)) = descriptor.params.first() else {
            return Ok(None);
        };
        let IrType::Array(elem) = array.ty() else {
            return Ok(None);
        };
        if !self.internal_classes.contains(operand)
            || self.is_runtime_interface(operand)
            || !self.is_ir_assignable(&elem.to_ir_type(), &IrType::Ref(operand.clone()))
        {
            return Ok(None);
        }
        let key = (
            class.clone(),
            method.name.clone(),
            method.descriptor.clone(),
        );
        let dropped = self.dropped_params.get(&key);
        if !(0..descriptor.params.len())
            .all(|i| dropped.is_some_and(|d| d.contains(&i)) == (i >= 2))
            || self.maybe_async.returns.contains(&key)
            || self.maybe_async.conditional_bodies.contains(&key)
        {
            return Ok(None);
        }
        let method_name = &self.resolver.methods[&key].ts_name;
        let class_name = &self.resolver.classes[class].ts_name;
        let operand_name = &self.resolver.classes[operand].ts_name;
        let value = if operand_name == "value" {
            "$value"
        } else {
            "value"
        };
        self.imports.use_internal_val(operand);
        self.imports.use_jdk_val("java/util/Arrays");
        let owner = self.imports.jdk_value_symbol("java/util/Arrays");
        let values = self.emit_expr(array)?;
        let instance = self.emit_expr(comparator)?;
        Ok(Some(format!(
            "{owner}.sortBy({values}, {instance}, {class_name}.prototype.{method_name}, {value} => {value} instanceof {operand_name})"
        )))
    }

    fn emit_invoke(
        &mut self,
        kind: InvokeKind,
        mref: &MemberRef,
        receiver: Option<&IrExpr>,
        args: &[IrExpr],
    ) -> Result<String> {
        if kind == InvokeKind::Static
            && mref.owner == "java/util/Arrays"
            && mref.name == "sort"
            && mref.descriptor == "([Ljava/lang/Object;Ljava/util/Comparator;)V"
            && let Some(sort) = self.typed_sort(args)?
        {
            return Ok(sort);
        }
        let md = parse_method_descriptor(&mref.descriptor)?;
        let callee_key = (
            mref.owner.clone(),
            mref.name.clone(),
            mref.descriptor.clone(),
        );
        let callee_nn_params = if self.internal_classes.contains(&mref.owner) {
            self.non_null_sigs.non_null_params.get(&callee_key)
        } else {
            None
        };
        let callee_dropped = if self.internal_classes.contains(&mref.owner) {
            self.dropped_params.get(&callee_key)
        } else {
            None
        };
        let mut arg_strs = Vec::with_capacity(args.len());
        let address_call =
            address_locals::is_address_call(&mref.owner, &mref.name, &mref.descriptor);
        let signature_args = self.generics.signature_method(mref);
        let variable_method = self.generics.variable_parameters(mref);
        let raw_owner = variable_method.and_then(|(key, params)| {
            let recv = receiver?;
            self.raw_iteration_receiver(recv, &key.0, params.iter().filter_map(|&i| args.get(i)))
                .then_some(key.0.as_str())
        });
        let raw_bound = raw_owner.and_then(|owner| self.generics.raw_member_bound(owner));
        let compare_operand = if kind != InvokeKind::Static
            && let Some(iface) = comparable::erased_interface(&mref.name, &mref.descriptor)
            && self.internal_classes.contains(&mref.owner)
        {
            if let Some(method) =
                self.resolver
                    .resolve_method(&mref.owner, &mref.name, &mref.descriptor)
            {
                self.generics.comparison_arg(&method.obf_owner, iface)
            } else {
                // An interface can inherit a comparison method without redeclaring it.
                self.generics
                    .comparison_arg(&mref.owner, iface)
                    .or_else(|| {
                        self.resolver
                            .all_ancestors(&mref.owner)
                            .iter()
                            .find_map(|owner| self.generics.comparison_arg(owner, iface))
                    })
            }
        } else {
            None
        };
        for (idx, (a, ft)) in args.iter().zip(md.params.iter()).enumerate() {
            if callee_dropped.is_some_and(|s| s.contains(&idx)) {
                continue;
            }
            // An Unsafe address computed as a number: no BigInt per access (address_locals.rs).
            let address_arg = address_call
                && idx == 0
                && (matches!(
                    a,
                    IrExpr::BinOp {
                        op: BinOp::LAdd | BinOp::LSub,
                        ..
                    }
                ) || matches!(a, IrExpr::Local(lv, _) if self.address_locals.contains(lv)));
            let raw = if address_arg {
                self.emit_address_number(a)?
            } else if let Some(operand) = compare_operand {
                // The JVM entry point accepts Object. Its original bridge checks the
                // argument after dynamic dispatch, including for invokespecial on super.
                let raw = self.emit_expr(a)?;
                let src = self.actual_ts_ir_type(a);
                if self.is_ir_assignable(&src, &IrType::from_field_type(operand)) {
                    raw
                } else {
                    let ty = field_type_to_ts(
                        operand,
                        self.resolver,
                        self.internal_classes,
                        self.imports,
                    );
                    if matches!(&src, IrType::Ref(c) if c == "java/lang/Object") {
                        format!("({raw} as {ty})")
                    } else {
                        format!("({raw} as unknown as {ty})")
                    }
                }
            } else {
                let bound = raw_bound
                    .as_ref()
                    .filter(|_| variable_method.is_some_and(|(_, params)| params.contains(&idx)));
                self.emit_member_value(
                    a,
                    ft,
                    bound.or_else(|| signature_args.and_then(|s| s.params[idx].as_ref())),
                )?
            };
            let raw = if matches!(receiver, Some(IrExpr::This(_)))
                && mref.owner == self.cf.this_class
                && self
                    .generics
                    .signature_members
                    .variable_params
                    .get(&callee_key)
                    .is_some_and(|set| set.contains(&idx))
            {
                self.emit_variable_member(a, ft, raw)
            } else {
                raw
            };
            let raw = if matches!(receiver, Some(IrExpr::This(_)))
                && mref.owner == self.cf.this_class
                && self.generics.is_elem_param(&callee_key, idx)
            {
                self.as_type_param(a, raw)
            } else {
                raw
            };
            let clean = strip_outer_parens_safe(&raw);
            let needs_nn = callee_nn_params.is_some_and(|set| set.contains(&idx));
            if needs_nn && (!self.expr_is_ts_non_null(a) || raw.ends_with(" | null)")) {
                arg_strs.push(format!("{}!", wrap_for_postfix(clean)));
            } else {
                arg_strs.push(clean.to_string());
            }
        }
        let args_joined = arg_strs.join(", ");
        if kind == InvokeKind::Interface
            && mref.owner == COMPARATOR
            && comparable::erased_interface(&mref.name, &mref.descriptor) == Some(COMPARATOR)
            && let Some(recv) = receiver
        {
            if !self.expr_is_ts_non_null(recv) {
                // invokeinterface checks for null only after the JVM has evaluated both operands.
                self.imports.use_jdk_val(COMPARATOR);
                let owner = self.imports.jdk_value_symbol(COMPARATOR);
                let value = self.emit_expr_as_ir_type(recv, &IrType::Ref(COMPARATOR.into()))?;
                return Ok(format!("{owner}.compare({value}, {args_joined})"));
            }
            let value = self.emit_receiver(recv, COMPARATOR)?;
            if self.is_raw_comparator(recv)
                || self
                    .known_comparison_operand(recv, COMPARATOR)
                    .is_some_and(|operand| {
                        let ty = IrType::from_field_type(&operand);
                        args.iter()
                            .all(|arg| self.is_ir_assignable(&self.actual_ts_ir_type(arg), &ty))
                    })
            {
                return Ok(format!("{value}.compare({args_joined})"));
            }
            // A raw view may still be a typed parameter, field, or factory result in TS.
            // Widen only the receiver. The implementation's bridge checks the arguments.
            self.imports.use_jdk_type(COMPARATOR);
            let owner = self.imports.jdk_symbol(COMPARATOR);
            return Ok(format!("({value} as {owner}).compare({args_joined})"));
        }
        // The planner kept the direct parent constructor and its first invokespecial.
        // Use the regular argument conversion and evaluation order at that instruction.
        if kind == InvokeKind::Special
            && mref.name == "<init>"
            && self.method.name == "<init>"
            && self.cf.super_class.as_ref() == Some(&mref.owner)
            && matches!(receiver, Some(IrExpr::This(_)))
            && self
                .ctor_plans
                .get(&self.cf.this_class)
                .is_some_and(|p| p.is_single_native_for(&self.method.descriptor))
            && self
                .ctor_plans
                .get(&mref.owner)
                .is_some_and(|p| p.is_single_native_for(&mref.descriptor))
        {
            return Ok(format!("super({args_joined})"));
        }
        let wrap_bool = |call: String| -> String {
            if md.ret == ReturnType::Type(FieldType::Base(BaseType::Boolean)) {
                format!("({call} ? 1 : 0)")
            } else {
                call
            }
        };

        if kind == InvokeKind::Static
            && mref.owner == "java/util/Objects"
            && mref.name == "requireNonNull"
            && mref.descriptor == "(Ljava/lang/Object;)Ljava/lang/Object;"
        {
            self.imports.use_jvm_val("requireNonNull");
            return Ok(format!("requireNonNull({args_joined})"));
        }

        if mref.owner.starts_with('[')
            && mref.name == "clone"
            && let Some(recv) = receiver
        {
            self.imports.use_jvm_val("ObjectOps");
            return Ok(format!("ObjectOps.clone({})", self.emit_expr(recv)?));
        }
        if (mref.owner == "java/lang/CharSequence"
            || (mref.owner == COMPARABLE
                && mref.name == "compareTo"
                && mref.descriptor == "(Ljava/lang/Object;)I"))
            && let Some(recv) = receiver
        {
            self.imports.use_jdk_val(&mref.owner);
            let args = if args_joined.is_empty() {
                String::new()
            } else {
                format!(", {args_joined}")
            };
            // checkcast precedes evaluation of the operand. Keep it on the receiver and
            // avoid a second interface test when dispatching the erased compareTo call.
            let name = if mref.owner == COMPARABLE
                && matches!(recv, IrExpr::CheckCast { target: IrType::Ref(c), .. } if c == COMPARABLE)
            {
                "compareToChecked"
            } else {
                &mref.name
            };
            return Ok(format!(
                "{}.{}({}{args})",
                self.imports.jdk_value_symbol(&mref.owner),
                name,
                self.emit_expr(recv)?
            ));
        }
        // Internal class method or constructor
        if self.internal_classes.contains(&mref.owner) {
            let rm = self
                .resolver
                .resolve_method(&mref.owner, &mref.name, &mref.descriptor);
            let ts_mname = rm.map(|r| r.ts_name.clone()).unwrap_or_else(|| {
                if mref.name == "remove"
                    && mref.descriptor == "()Ljava/lang/Object;"
                    && self
                        .resolver
                        .superclass_chain(&mref.owner)
                        .iter()
                        .any(|s| s == "java/util/AbstractQueue")
                {
                    "removeHead".into()
                } else {
                    sanitize_member_ident(&mref.name)
                }
            });
            let resolved_owner = rm
                .map(|r| r.obf_owner.as_str())
                .unwrap_or(mref.owner.as_str());
            let resolved_key = (
                resolved_owner.to_string(),
                mref.name.clone(),
                mref.descriptor.clone(),
            );
            // A mapped body can suspend on a branch. A virtual call can also reach mixed targets.
            let call_await = if self.maybe_async.conditional_bodies.contains(&resolved_key) {
                Some(CallAwait::IfPromise)
            } else {
                self.maybe_async
                    .calls
                    .get(&resolved_key)
                    .or_else(|| self.maybe_async.calls.get(&callee_key))
                    .copied()
            };
            let inherited_wait = rm.is_none()
                && self
                    .resolver
                    .superclass_chain(&mref.owner)
                    .iter()
                    .any(|sup| is_blocking_jdk_call(sup, &mref.name, &mref.descriptor));
            let target_is_async = inherited_wait
                || match call_await {
                    Some(CallAwait::Always) => true,
                    Some(CallAwait::IfPromise) => false,
                    None => {
                        self.async_methods.contains(&resolved_key)
                            || self.async_methods.contains(&callee_key)
                    }
                };
            let await_if_promise = call_await == Some(CallAwait::IfPromise);
            let fire_and_forget = rm.is_some_and(|method| method.fire_and_forget);

            let raw_call = if kind == InvokeKind::Static {
                self.imports.use_internal_val(&mref.owner);
                let owner_ts = &self.resolver.classes[&mref.owner].ts_name;
                if !self.module_init
                    && mref.owner == self.cf.this_class
                    && self
                        .null_prefixes
                        .get(&callee_key)
                        .is_some_and(|p| matches!(args.get(p.param), Some(IrExpr::Null)))
                {
                    format!("{owner_ts}.#{ts_mname}WithNull({args_joined})")
                } else {
                    format!("{owner_ts}.{ts_mname}({args_joined})")
                }
            } else {
                let recv_expr = receiver.unwrap();
                // `super.<init>(...)` or `super.foo(...)`
                if kind == InvokeKind::Special
                    && matches!(recv_expr, IrExpr::This(_))
                    && mref.owner != self.cf.this_class
                {
                    if mref.name == "<init>"
                        && args.is_empty()
                        && self.ctor_plans.get(&mref.owner).is_some_and(|p| {
                            matches!(
                                p,
                                ClassCtorPlan::SingleNative {
                                    is_zero_arg: true,
                                    ..
                                } | ClassCtorPlan::DefaultEmpty
                            )
                        })
                    {
                        return Ok(format!("/* super.<init>({}) */ void 0", mref.owner));
                    }
                    format!("super.{ts_mname}({args_joined})")
                } else {
                    let recv = self.emit_receiver(recv_expr, &mref.owner)?;
                    let recv = if let Some(owner) = raw_owner {
                        self.imports.use_internal_type(owner);
                        format!("({recv} as {})", self.resolver.classes[owner].ts_name)
                    } else {
                        recv
                    };
                    format!("{recv}.{ts_mname}({args_joined})")
                }
            };
            let awaited = if target_is_async || await_if_promise {
                if fire_and_forget {
                    format!("void {raw_call}")
                } else if await_if_promise {
                    let value_ts = if self.non_null_sigs.non_null_returns.contains(&callee_key)
                        || self.non_null_sigs.non_null_returns.contains(&resolved_key)
                    {
                        match &md.ret {
                            ReturnType::Void => "void".to_string(),
                            ReturnType::Type(ft) => non_null_field_type_to_ts(
                                ft,
                                self.resolver,
                                self.internal_classes,
                                self.imports,
                            ),
                        }
                    } else {
                        return_type_to_ts(
                            &md.ret,
                            self.resolver,
                            self.internal_classes,
                            self.imports,
                        )
                    };
                    let waited = self.wrap_await(format!("($mp as Promise<{value_ts}>)"));
                    format!(
                        "(($mp = {raw_call}, ($mp as object) instanceof Promise) ? {waited} : ($mp as {value_ts}))"
                    )
                } else {
                    self.wrap_await(raw_call)
                }
            } else {
                raw_call
            };
            return Ok(wrap_bool(awaited));
        }

        // External / JDK methods
        // 1. `super.<init>` on a JDK superclass inside a decompiled constructor
        if kind == InvokeKind::Special
            && mref.name == "<init>"
            && matches!(receiver, Some(IrExpr::This(_)))
        {
            if mref.owner == "java/lang/Object" || args.is_empty() {
                return Ok(format!("/* super.<init>({}) */ void 0", mref.owner));
            }
            return Ok(format!("super.$jdkInit({args_joined})"));
        }

        // 1b. External `<init>` on a cross-block receiver (e.g. ternary/try between NEW and INVOKESPECIAL)
        if kind == InvokeKind::Special && mref.name == "<init>" {
            if mref.owner == "java/lang/Object" {
                return Ok("/* Object.<init>() */ void 0".to_string());
            }
            let recv = self.emit_receiver(receiver.unwrap(), &mref.owner)?;
            let constructed = self.emit_new_external(&mref.owner, &mref.descriptor, args)?;
            return Ok(format!("Object.assign({recv} as object, {constructed})"));
        }

        // 2. `java/lang/String` lowered to static `StringOps` helpers
        if mref.owner == "java/lang/String" {
            self.imports.use_jvm_val("StringOps");
            if kind == InvokeKind::Static {
                let helper = match (mref.name.as_str(), mref.descriptor.as_str()) {
                    ("format", "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;") => {
                        "format"
                    }
                    ("valueOf", "(I)Ljava/lang/String;") => "valueOfInt",
                    ("valueOf", "(J)Ljava/lang/String;") => "valueOfLong",
                    ("valueOf", "(Z)Ljava/lang/String;") => "valueOfBool",
                    ("valueOf", "(C)Ljava/lang/String;") => "valueOfChar",
                    ("valueOf", "([C)Ljava/lang/String;") => "fromChars",
                    ("valueOf", "(Ljava/lang/Object;)Ljava/lang/String;") => "valueOfObj",
                    _ => "valueOfObj",
                };
                return Ok(wrap_bool(format!("StringOps.{helper}({args_joined})")));
            }
            let recv = self
                .emit_expr_as_ir_type(receiver.unwrap(), &IrType::Ref("java/lang/String".into()))?;
            let helper = match (mref.name.as_str(), mref.descriptor.as_str()) {
                ("indexOf", "(I)I") => "indexOfChar",
                ("indexOf", "(Ljava/lang/String;)I") => "indexOfStr",
                ("indexOf", "(Ljava/lang/String;I)I") => "indexOfStrFrom",
                ("lastIndexOf", "(Ljava/lang/String;)I") => "lastIndexOfStr",
                ("lastIndexOf", "(I)I") => "lastIndexOfChar",
                ("substring", "(I)Ljava/lang/String;") => "substringFrom",
                ("substring", "(II)Ljava/lang/String;") => "substringRange",
                ("getBytes", "()[B") => "getBytesAll",
                ("getBytes", "(Ljava/lang/String;)[B") => "getBytesCharset",
                ("getBytes", "(II[BI)V") => "getBytesRange",
                (name, _) => name,
            };
            let call = if args_joined.is_empty() {
                format!("StringOps.{helper}({recv})")
            } else {
                format!("StringOps.{helper}({recv}, {args_joined})")
            };
            return Ok(wrap_bool(call));
        }

        // 3. `java/lang/Object` methods (can be called on strings, arrays, or objects)
        if mref.owner == "java/lang/Object" {
            self.imports.use_jvm_val("ObjectOps");
            let recv = self.emit_expr(receiver.unwrap())?;
            // `wait()` in a `sync` method cannot suspend; it throws rather than leave a waiter
            // behind that would take a later `notify` meant for someone else.
            if mref.name == "wait" && self.forced_sync() {
                return Ok(format!("ObjectOps.waitInSync({recv})"));
            }
            let call = if args_joined.is_empty() {
                format!("ObjectOps.{}({recv})", mref.name)
            } else {
                format!("ObjectOps.{}({recv}, {args_joined})", mref.name)
            };
            let call = if is_blocking_jdk_call(&mref.owner, &mref.name, &mref.descriptor) {
                self.wrap_await(call)
            } else {
                call
            };
            return Ok(wrap_bool(call));
        }

        // 4. `java/lang/Math` intrinsics
        if mref.owner == "java/lang/Math" {
            if mref.descriptor == "(JJ)J" || mref.descriptor == "(J)J" {
                let helper = match mref.name.as_str() {
                    "min" => Some("longMin"),
                    "max" => Some("longMax"),
                    "abs" => Some("longAbs"),
                    _ => None,
                };
                if let Some(helper) = helper {
                    self.imports.use_jvm_val(helper);
                    return Ok(format!("{helper}({args_joined})"));
                }
            }
            if mref.name == "ulp" && mref.descriptor == "(F)F" {
                self.imports.use_jdk_val("java/lang/Float");
                return Ok(format!(
                    "{}.ulp({args_joined})",
                    self.imports.jdk_symbol("java/lang/Float")
                ));
            }
            if mref.name == "round" && mref.descriptor == "(D)J" {
                self.imports.use_jvm_val("doubleToLong");
                return Ok(format!("doubleToLong(Math.round({args_joined}))"));
            }
            // Java 8 Math.toRadians divides first, including for very large angles.
            if mref.name == "toRadians" && mref.descriptor == "(D)D" {
                return Ok(format!("(({args_joined}) / 180 * Math.PI)"));
            }
            return Ok(wrap_bool(format!("Math.{}({args_joined})", mref.name)));
        }

        // A caught Java exception can be a native JS error (e.g. a null array read).
        // javac may qualify inherited printStackTrace calls with the catch type.
        let throwable_helper = match (mref.name.as_str(), mref.descriptor.as_str()) {
            (
                "printStackTrace",
                "()V" | "(Ljava/io/PrintStream;)V" | "(Ljava/io/PrintWriter;)V",
            ) => self
                .hierarchy
                .is_subclass(&mref.owner, "java/lang/Throwable"),
            ("toString" | "getMessage", "()Ljava/lang/String;") => {
                mref.owner == "java/lang/Throwable"
            }
            _ => false,
        };
        if kind == InvokeKind::Virtual && throwable_helper {
            self.imports.use_jvm_val("ThrowableOps");
            let recv = self.emit_expr(receiver.unwrap())?;
            let call = if args_joined.is_empty() {
                format!("ThrowableOps.{}({recv})", mref.name)
            } else {
                format!("ThrowableOps.{}({recv}, {args_joined})", mref.name)
            };
            return Ok(wrap_bool(call));
        }

        let is_blocking_jdk = is_blocking_jdk_call(&mref.owner, &mref.name, &mref.descriptor);

        // 6. General runtime class call
        let raw_jdk_call = if kind == InvokeKind::Static {
            self.imports.use_jdk_val(&mref.owner);
            let sym = self.imports.jdk_value_symbol(&mref.owner);
            format!("{sym}.{}({args_joined})", mref.name)
        } else {
            let recv_expr = receiver.unwrap();
            let method_ts = if matches!(
                mref.owner.as_str(),
                "java/util/List"
                    | "java/util/ArrayList"
                    | "java/util/LinkedList"
                    | "java/util/AbstractList"
            ) {
                match (mref.name.as_str(), mref.descriptor.as_str()) {
                    ("remove", "(I)Ljava/lang/Object;") => "removeAt",
                    ("remove", "(Ljava/lang/Object;)Z") => "removeValue",
                    ("add", "(ILjava/lang/Object;)V") => "addAt",
                    _ => mref.name.as_str(),
                }
            } else if matches!(
                // std's `AbstractQueue` and its subclasses: `remove()` beside `remove(Object)`.
                mref.owner.as_str(),
                "java/util/AbstractQueue"
                    | "java/util/PriorityQueue"
                    | "java/util/concurrent/ArrayBlockingQueue"
                    | "java/util/concurrent/ConcurrentLinkedQueue"
                    | "java/util/concurrent/LinkedBlockingQueue"
            ) && mref.name == "remove"
                && mref.descriptor == "()Ljava/lang/Object;"
            {
                "removeHead"
            } else if matches!(
                mref.owner.as_str(),
                "java/lang/StringBuffer" | "java/lang/StringBuilder"
            ) && mref.name == "append"
            {
                match mref.descriptor.as_str() {
                    "(C)Ljava/lang/StringBuffer;" | "(C)Ljava/lang/StringBuilder;" => "appendChar",
                    "([C)Ljava/lang/StringBuffer;" | "([C)Ljava/lang/StringBuilder;" => {
                        "appendChars"
                    }
                    _ => "append",
                }
            } else {
                mref.name.as_str()
            };
            if kind == InvokeKind::Special && matches!(recv_expr, IrExpr::This(_)) {
                format!("super.{method_ts}({args_joined})")
            } else {
                let recv = self.emit_receiver(recv_expr, &mref.owner)?;
                format!("{recv}.{method_ts}({args_joined})")
            }
        };
        let awaited = if is_blocking_jdk {
            self.wrap_await(raw_jdk_call)
        } else {
            raw_jdk_call
        };
        Ok(wrap_bool(awaited))
    }

    fn expr_is_ts_non_null(&self, expr: &IrExpr) -> bool {
        match expr {
            IrExpr::This(_)
            | IrExpr::Alloc(_)
            | IrExpr::NewExternal { .. }
            | IrExpr::NewObject { .. }
            | IrExpr::NewArray { .. }
            | IrExpr::ArrayInit { .. }
            | IrExpr::MultiANewArray { .. }
            | IrExpr::StringConst(_)
            | IrExpr::StringConcat(_)
            | IrExpr::ClassConst(_) => true,
            IrExpr::GetStatic { field, .. } => {
                (field.owner == "java/lang/System" && field.name == "out")
                    || self
                        .non_null
                        .static_fields
                        .contains(&(field.owner.clone(), field.name.clone()))
                    || self.non_null_sigs.non_null_fields.contains(&(
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    ))
            }
            IrExpr::Local(lv, _) => self.non_null.locals.contains(lv),
            IrExpr::Temp(id, _) => self.non_null.temps.contains(id),
            IrExpr::StackReg(r, _) => self.non_null.stacks.contains(r),
            IrExpr::GetField {
                receiver, field, ..
            } => {
                (matches!(receiver.as_ref(), IrExpr::This(_))
                    && self.non_null.this_fields.contains(&field.name))
                    || (matches!(
                        receiver.as_ref(),
                        IrExpr::GetField {
                            receiver: inner_r,
                            field: outer_f,
                            ..
                        } if matches!(inner_r.as_ref(), IrExpr::This(_))
                            && self.expr_is_ts_non_null(receiver)
                            && self
                                .non_null
                                .this_nested_fields
                                .contains(&(outer_f.name.clone(), field.name.clone()))
                    ))
                    || self.non_null_sigs.non_null_fields.contains(&(
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    ))
            }
            IrExpr::Invoke { method, .. } => {
                if is_known_non_null_jdk_method(&method.owner, &method.name) {
                    return true;
                }
                self.non_null_sigs.non_null_returns.contains(&(
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                ))
            }
            IrExpr::ArrayLoad { array, .. } => {
                matches!(array.as_ref(), IrExpr::Local(lv, _) if self.non_null_elem_arrays.contains(lv))
            }
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => self.expr_is_ts_non_null(then_expr) && self.expr_is_ts_non_null(else_expr),
            _ => false,
        }
    }

    fn emit_receiver(&mut self, receiver: &IrExpr, expected_owner: &str) -> Result<String> {
        if matches!(receiver, IrExpr::This(_)) {
            return Ok("this".to_string());
        }
        self.note_known_null_use(receiver);
        let raw = self.emit_expr(receiver)?;
        let recv_ty = self.actual_ts_ir_type(receiver);
        // TypeScript narrows it to `null` here (a loop that ran until it was null; the bytecode
        // tests it first, so this is a dead path): `x!` is `never` and `null as T` is TS2352.
        let known_null =
            matches!(receiver, IrExpr::Local(lv, _) if self.non_null.null_locals.contains(lv));
        let needs_cast = known_null
            || match &recv_ty {
                IrType::Ref(cls) => {
                    cls != expected_owner && !self.is_subclass_of(cls, expected_owner)
                }
                _ => true,
            };
        if needs_cast {
            let expected_ts = non_null_class_ts(
                expected_owner,
                self.resolver,
                self.internal_classes,
                self.imports,
            );
            let target = IrType::Ref(expected_owner.to_string());
            let arg = self
                .generics
                .expr_arg(&self.method_key(), receiver, &self.generic_temps)
                .filter(|arg| {
                    (!generics::map_or_entry(expected_owner)
                        || matches!(arg, generics::Arg::Map { .. }))
                        && (!matches!(arg, generics::Arg::Var)
                            || (!self.method.access_flags.is_static()
                                && self.generics.bound.contains_key(&self.cf.this_class)))
                });
            let expected_ts = generic_ts(
                expected_ts,
                &target,
                arg,
                self.generics,
                self.resolver,
                self.internal_classes,
                self.imports,
            );
            if known_null {
                return Ok(format!("({raw} as unknown as {expected_ts})"));
            }
            Ok(self.ts_cast(&raw, &recv_ty, &target, &expected_ts))
        } else if self.expr_is_ts_non_null(receiver) {
            Ok(wrap_for_postfix(&raw))
        } else {
            Ok(format!("{}!", wrap_for_postfix(&raw)))
        }
    }

    /// Renders a TypeScript cast of `raw` (statically `src`) to `target`. The JVM verifier lets
    /// an `invokeinterface` receiver or a `checkcast` source be any reference type, so the two
    /// types can be unrelated classes/interfaces; TypeScript rejects such a direct `as` (TS2352)
    /// and the cast must go through `unknown`.
    /// Only casts where the source is an internal class are judged against external targets,
    /// because an internal class's full ancestor set is known and an external type cannot be a
    /// subclass of an internal class (so casting e.g. a base class to an AWT listener interface
    /// implemented only by a subclass requires `as unknown as` to avoid TS2352).
    fn ts_cast(&self, raw: &str, src: &IrType, target: &IrType, target_ts: &str) -> String {
        let related = match (src, target) {
            (IrType::Ref(s), IrType::Ref(t))
                if self.internal_classes.contains(s) && self.internal_classes.contains(t) =>
            {
                self.is_subclass_of(t, s) || self.is_subclass_of(s, t)
            }
            (IrType::Ref(s), IrType::Ref(t))
                if self.internal_classes.contains(s) && t != "java/lang/Object" =>
            {
                self.is_subclass_of(s, t)
            }
            _ => true,
        };
        if related {
            format!("({raw} as {target_ts})")
        } else {
            format!("({raw} as unknown as {target_ts})")
        }
    }

    fn is_subclass_of(&self, sub: &str, sup: &str) -> bool {
        if sub == sup || sup == "java/lang/Object" || generics::jdk_collection_subtype(sub, sup) {
            return true;
        }
        if matches!(
            (sub, sup),
            (
                "java/lang/Boolean"
                    | "java/lang/Byte"
                    | "java/lang/Short"
                    | "java/lang/Character"
                    | "java/lang/Integer"
                    | "java/lang/Long"
                    | "java/lang/Float"
                    | "java/lang/Double"
                    | "java/lang/String"
                    | "java/math/BigInteger",
                COMPARABLE
            ) | (
                "java/security/spec/ECFieldFp" | "java/security/spec/ECFieldF2m",
                "java/security/spec/ECField"
            ) | ("javax/net/ssl/SSLSocket", "java/net/Socket")
                | (
                    "javax/net/ssl/HttpsURLConnection",
                    "java/net/HttpURLConnection" | "java/net/URLConnection"
                )
                | ("java/net/HttpURLConnection", "java/net/URLConnection")
        ) {
            return true;
        }
        if self.hierarchy.is_subclass(sub, sup) {
            return true;
        }
        if self.internal_classes.contains(sub) {
            return self.resolver.all_ancestors(sub).iter().any(|a| {
                a == sup || (!self.internal_classes.contains(a) && self.is_subclass_of(a, sup))
            });
        }
        false
    }

    fn emit_static_field_ref(&mut self, field: &MemberRef) -> String {
        if self.internal_classes.contains(&field.owner) {
            self.imports.use_internal_val(&field.owner);
            let owner_ts = &self.resolver.classes[&field.owner].ts_name;
            let fname = self.resolve_field_ts_name(field);
            format!("{owner_ts}.{fname}")
        } else {
            self.imports.use_jdk_val(&field.owner);
            let sym = self.imports.jdk_symbol(&field.owner);
            format!("{sym}.{}", field.name)
        }
    }

    fn resolve_field_ts_name(&self, field: &MemberRef) -> String {
        self.resolver
            .resolve_field(&field.owner, &field.name, &field.descriptor)
            .map(|rf| rf.ts_name.clone())
            .unwrap_or_else(|| sanitize_member_ident(&field.name))
    }

    fn emit_expr_as_field_type(&mut self, expr: &IrExpr, ft: &FieldType) -> Result<String> {
        if let FieldType::Base(ty @ (BaseType::Byte | BaseType::Short | BaseType::Char)) = ft {
            return self.emit_narrow_int(expr, *ty);
        }
        if *ft == FieldType::Base(BaseType::Boolean) {
            if let IrExpr::IntConst(v) = expr {
                return Ok(if *v != 0 {
                    "true".to_string()
                } else {
                    "false".to_string()
                });
            }
            if let Some(bool_expr) = self.try_emit_native_bool_expr(expr)? {
                return Ok(bool_expr);
            }
            let e = self.emit_expr(expr)?;
            if matches!(expr, IrExpr::Local(_, _)) {
                return Ok(format!("!!{e}"));
            }
            if !e.contains(' ') {
                return Ok(format!("({e} !== 0)"));
            }
            return Ok(format!("(({e}) !== 0)"));
        }
        let target_ir = IrType::from_field_type(ft);
        self.emit_contextual_expr(expr, &target_ir)
    }

    fn emit_narrow_int(&mut self, expr: &IrExpr, ty: BaseType) -> Result<String> {
        match expr {
            IrExpr::IntConst(v) => Ok(self.imports.int_literal(*v, ty)),
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => self.emit_ternary(cond, then_expr, else_expr, |ctx, arm| {
                ctx.emit_narrow_int(arm, ty)
            }),
            _ => self.emit_expr_as_ir_type(expr, &IrType::Int),
        }
    }

    fn is_ir_assignable(&self, src: &IrType, target: &IrType) -> bool {
        if src == target || matches!(src, IrType::Null) {
            return true;
        }
        match (src, target) {
            (IrType::Int, IrType::Int)
            | (IrType::Long, IrType::Long)
            | (IrType::Float, IrType::Float)
            | (IrType::Double, IrType::Double) => true,
            (_, IrType::Ref(cls)) if cls == "java/lang/Object" => true,
            (IrType::Ref(a), IrType::Ref(b)) => self.is_subclass_of(a, b),
            (IrType::Array(a), IrType::Array(b)) => self.is_array_elem_assignable(a, b),
            _ => false,
        }
    }

    fn is_array_elem_assignable(&self, src: &ArrayElemType, target: &ArrayElemType) -> bool {
        if src == target {
            return true;
        }
        match (src, target) {
            (ArrayElemType::Ref(a), ArrayElemType::Ref(b)) => self.is_subclass_of(a, b),
            (ArrayElemType::Array(a), ArrayElemType::Array(b)) => {
                self.is_array_elem_assignable(a, b)
            }
            // In TypeScript, `Array<Array<T>>` is covariant into `Array<unknown>` (`Object[]`),
            // while typed arrays (`Int8Array`, etc.) are not `Array<unknown>`.
            (ArrayElemType::Array(_), ArrayElemType::Ref(b)) if b == "java/lang/Object" => true,
            _ => false,
        }
    }

    /// `fcmpg`/`fcmpl` (or `dcmp*`) of `a` and `b`, compared with 0 by `op`, as a plain comparison
    /// of `a` and `b`. Ordered JS comparisons are false for NaN; the `G` forms compare NaN as 1 and
    /// the `L` forms as -1, so a test that NaN would pass becomes the negated opposite comparison
    /// (`cmpg(a, b) > 0` is `!(a <= b)`). `-0` and `0` are equal in both.
    fn emit_float_compare(
        &mut self,
        cmp: BinOp,
        op: CmpOp,
        a: &IrExpr,
        b: &IrExpr,
    ) -> Result<String> {
        let nan_is_greater = matches!(cmp, BinOp::FCmpG | BinOp::DCmpG);
        let l = self.emit_expr(a)?;
        let r = self.emit_expr(b)?;
        let (sym, negate) = match (op, nan_is_greater) {
            (CmpOp::Eq, _) => ("===", false),
            (CmpOp::Ne, _) => ("!==", false),
            (CmpOp::Lt, true) => ("<", false),
            (CmpOp::Le, true) => ("<=", false),
            (CmpOp::Gt, true) => ("<=", true),
            (CmpOp::Ge, true) => ("<", true),
            (CmpOp::Lt, false) => (">=", true),
            (CmpOp::Le, false) => (">", true),
            (CmpOp::Gt, false) => (">", false),
            (CmpOp::Ge, false) => (">=", false),
        };
        Ok(if negate {
            format!("!({l} {sym} {r})")
        } else {
            format!("{l} {sym} {r}")
        })
    }

    /// The array of an access that needs no bounds check, ready for `[i]`. A null array throws a
    /// TypeError there, as the checked helpers do.
    fn emit_raw_array(&mut self, array: &IrExpr, arr_ty: &IrType) -> Result<String> {
        let a = self.emit_expr_as_ir_type(array, arr_ty)?;
        let uncast = self.is_ir_assignable(&self.actual_ts_ir_type(array), arr_ty);
        let a = wrap_for_postfix(&a);
        Ok(if uncast && self.expr_is_ts_non_null(array) {
            a
        } else {
            format!("{a}!")
        })
    }

    /// Raw assignments and array literals supply a contextual type. Checked helpers can
    /// infer their generic arguments from the value and need its explicit reference type.
    fn emit_array_element(
        &mut self,
        expr: &IrExpr,
        elem: &ArrayElemType,
        contextual: bool,
    ) -> Result<String> {
        let ty = array_int_type(elem);
        if ty != BaseType::Int {
            return self.emit_narrow_int(expr, ty);
        }
        if contextual {
            self.emit_contextual_expr(expr, &elem.to_ir_type())
        } else {
            self.emit_expr_as_ir_type(expr, &elem.to_ir_type())
        }
    }

    fn emit_array_init(&mut self, elem: &ArrayElemType, elements: &[IrExpr]) -> Result<String> {
        let mut rendered = Vec::with_capacity(elements.len());
        for el in elements {
            let value = self.emit_array_element(el, elem, true)?;
            rendered.push(strip_outer_parens_safe(&value).to_string());
        }
        Ok(emit_array_init_literal(elem, &rendered))
    }

    /// A declared destination, parameter or return type supplies the literal's element type.
    fn emit_contextual_expr(&mut self, expr: &IrExpr, target: &IrType) -> Result<String> {
        if let (IrExpr::ArrayInit { elem, elements }, IrType::Array(expected)) = (expr, target)
            && self.is_array_elem_assignable(elem, expected)
        {
            return self.emit_array_init(elem, elements);
        }
        // anything is assignable to `unknown`: `[a, b]` needs no `as Array<T>` there
        if let (IrExpr::ArrayInit { elem, elements }, IrType::Ref(cls)) = (expr, target)
            && cls == "java/lang/Object"
        {
            return self.emit_array_init(elem, elements);
        }
        self.emit_expr_as_ir_type(expr, target)
    }

    fn emit_expr_as_ir_type(&mut self, expr: &IrExpr, target: &IrType) -> Result<String> {
        let e = self.emit_expr(expr)?;
        let src = self.actual_ts_ir_type(expr);
        if self.is_ir_assignable(&src, target) {
            return Ok(e);
        }
        let ts_ty = ir_type_to_ts(target, self.resolver, self.internal_classes, self.imports);
        Ok(self.ts_cast(&e, &src, target, &ts_ty))
    }

    fn actual_ts_ir_type(&self, expr: &IrExpr) -> IrType {
        if let Some(t) = self.generic_elem_type(expr) {
            return t;
        }
        match expr {
            IrExpr::Local(lv, _) => self.local_type(*lv),
            IrExpr::StackReg(reg, fallback) => self
                .ir
                .stack_regs
                .get(reg)
                .cloned()
                .unwrap_or_else(|| fallback.clone()),
            IrExpr::Temp(id, fallback) => self
                .temp_types
                .get(id)
                .cloned()
                .unwrap_or_else(|| fallback.clone()),
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ty,
                ..
            } => {
                let t_ty = self.actual_ts_ir_type(then_expr);
                let e_ty = self.actual_ts_ir_type(else_expr);
                if t_ty == e_ty {
                    t_ty
                } else if matches!(t_ty, IrType::Null) {
                    e_ty
                } else if matches!(e_ty, IrType::Null) {
                    t_ty
                } else if matches!((&t_ty, &e_ty), (IrType::Ref(a), IrType::Ref(b)) if self.is_subclass_of(a, b))
                {
                    e_ty
                } else if matches!((&t_ty, &e_ty), (IrType::Ref(a), IrType::Ref(b)) if self.is_subclass_of(b, a))
                {
                    t_ty
                } else if matches!(ty, IrType::Ref(_) | IrType::Array(_)) {
                    IrType::Ref("java/lang/Object".to_string())
                } else {
                    ty.clone()
                }
            }
            _ => expr.ty(),
        }
    }

    fn emit_new_array(&mut self, elem: &ArrayElemType, len: &str) -> String {
        match elem {
            ArrayElemType::Boolean => format!("new Uint8Array({len})"),
            ArrayElemType::Byte => format!("new Int8Array({len})"),
            ArrayElemType::Short => format!("new Int16Array({len})"),
            ArrayElemType::Char => format!("new Uint16Array({len})"),
            ArrayElemType::Int => format!("new Int32Array({len})"),
            ArrayElemType::Long => format!("new BigInt64Array({len})"),
            ArrayElemType::Float => format!("new Float32Array({len})"),
            ArrayElemType::Double => format!("new Float64Array({len})"),
            ArrayElemType::Ref(_) | ArrayElemType::Array(_) => {
                let elem_ts = ir_type_to_ts(
                    &elem.to_ir_type(),
                    self.resolver,
                    self.internal_classes,
                    self.imports,
                );
                format!("new Array<{elem_ts}>({len}).fill(null)")
            }
        }
    }

    /// An operand of `op` as text. Constant operands of `&`, `|` and `^` print as the bit masks
    /// they are (`0xff00`, `~0x7f`). Under an operator that truncates its operands to 32 bits
    /// anyway, an unsigned shift, add or subtract drops its own `| 0`.
    fn emit_operand_of(&mut self, op: BinOp, e: &IrExpr) -> Result<String> {
        // Math.imul, intDivide and intRemainder also coerce both arguments before computing.
        let truncates = matches!(
            op,
            BinOp::IAnd
                | BinOp::IOr
                | BinOp::IXor
                | BinOp::IShl
                | BinOp::IShr
                | BinOp::IUShr
                | BinOp::IMul
                | BinOp::IDiv
                | BinOp::IRem
        );
        match e {
            IrExpr::IntConst(v) if matches!(op, BinOp::IAnd | BinOp::IOr | BinOp::IXor) => {
                Ok(self.imports.int_mask(*v))
            }
            IrExpr::LongConst(v) if matches!(op, BinOp::LAnd | BinOp::LOr | BinOp::LXor) => {
                Ok(self.imports.long_mask(*v))
            }
            IrExpr::BinOp {
                op: BinOp::IAdd | BinOp::ISub,
                ..
            } if truncates => self.emit_int_sum(e, false),
            IrExpr::BinOp {
                op: BinOp::IUShr,
                lhs,
                rhs,
                ..
            } if truncates => {
                let l = self.emit_operand_of(BinOp::IUShr, lhs)?;
                let r = self.emit_operand_of(BinOp::IUShr, rhs)?;
                Ok(format!("({} >>> {})", wrap_operand(&l), wrap_operand(&r)))
            }
            _ => self.emit_expr(e),
        }
    }

    fn emit_int_sum(&mut self, e: &IrExpr, signed: bool) -> Result<String> {
        int_sum::emit(e, signed, |term, packed| match term {
            IrExpr::IntConst(v) if packed => Ok(self.imports.int_mask(*v)),
            _ => self.emit_expr(term),
        })
    }

    /// `(int)` of a long expression that `long_narrows`, done in int arithmetic: the low 32 bits
    /// of `&`, `|`, `^`, `+`, `-`, `*` (and of a left shift by less than 32) depend only on the
    /// low 32 bits of the operands, so `(int)(key & (long)mask)` is `(int)key & mask` and no
    /// BigInt is made for `mask`. Operands are emitted in their order.
    fn emit_long_as_int(&mut self, e: &IrExpr) -> Result<String> {
        match e {
            IrExpr::UnOp {
                op: UnOp::I2L,
                operand,
                ..
            } => self.emit_expr(operand),
            IrExpr::LongConst(v) => Ok(self.imports.int_literal(*v as i32, BaseType::Int)),
            IrExpr::BinOp { op, lhs, rhs, .. } => {
                let int_op = int_op_of_long(*op).expect("long_narrows checked the operator");
                let l = self.emit_low_int(int_op, lhs)?;
                // a shift's distance is an int already
                let r = if matches!(int_op, BinOp::IShl) {
                    self.emit_expr(rhs)?
                } else {
                    self.emit_low_int(int_op, rhs)?
                };
                Ok(self.emit_binop(int_op, &l, &r))
            }
            _ => unreachable!("long_narrows checked the expression"),
        }
    }

    /// The low 32 bits of a long operand of `op` (an int operator) as an int.
    fn emit_low_int(&mut self, op: BinOp, e: &IrExpr) -> Result<String> {
        if let IrExpr::LongConst(v) = e
            && matches!(op, BinOp::IAnd | BinOp::IOr | BinOp::IXor)
        {
            return Ok(self.imports.int_mask(*v as i32));
        }
        if long_narrows(e) {
            return self.emit_long_as_int(e);
        }
        let v = self.emit_expr(e)?;
        Ok(self.emit_unop(UnOp::L2I, &v))
    }

    fn emit_binop(&mut self, op: BinOp, l: &str, r: &str) -> String {
        let la = wrap_operand(l);
        let ra = wrap_operand(r);
        match op {
            BinOp::IAdd => format!("(({la} + {ra}) | 0)"),
            BinOp::ISub => format!("(({la} - {ra}) | 0)"),
            BinOp::IMul => format!("Math.imul({l}, {r})"),
            BinOp::IDiv => {
                self.imports.use_jvm_val("intDivide");
                format!("intDivide({l}, {r})")
            }
            BinOp::IRem => {
                self.imports.use_jvm_val("intRemainder");
                format!("intRemainder({l}, {r})")
            }
            BinOp::IShl => format!("({la} << {ra})"),
            BinOp::IShr => format!("({la} >> {ra})"),
            BinOp::IUShr => format!("(({la} >>> {ra}) | 0)"),
            BinOp::IAnd => format!("({la} & {ra})"),
            BinOp::IOr => format!("({la} | {ra})"),
            BinOp::IXor => format!("({la} ^ {ra})"),

            BinOp::LAdd => format!("BigInt.asIntN(64, {la} + {ra})"),
            BinOp::LSub => format!("BigInt.asIntN(64, {la} - {ra})"),
            BinOp::LMul => format!("BigInt.asIntN(64, {la} * {ra})"),
            BinOp::LDiv => {
                self.imports.use_jvm_val("longDivide");
                format!("longDivide({l}, {r})")
            }
            BinOp::LRem => {
                self.imports.use_jvm_val("longRemainder");
                format!("longRemainder({l}, {r})")
            }
            BinOp::LShl => {
                if let Ok(n) = r.trim().parse::<i32>() {
                    format!("BigInt.asIntN(64, {la} << {}n)", n & 63)
                } else {
                    format!("BigInt.asIntN(64, {la} << BigInt({ra} & 63))")
                }
            }
            // Longs are always held in the signed 64-bit range, and `>>`, `&`, `|` and `^` of
            // values in it stay in it: no BigInt.asIntN(64, ...) around them.
            BinOp::LShr => {
                if let Ok(n) = r.trim().parse::<i32>() {
                    format!("({la} >> {}n)", n & 63)
                } else {
                    format!("({la} >> BigInt({ra} & 63))")
                }
            }
            BinOp::LUShr => {
                self.imports.use_jvm_val("longUshr");
                format!("longUshr({l}, {r})")
            }
            BinOp::LAnd => format!("({la} & {ra})"),
            BinOp::LOr => format!("({la} | {ra})"),
            BinOp::LXor => format!("({la} ^ {ra})"),

            BinOp::FAdd => format!("Math.fround({la} + {ra})"),
            BinOp::FSub => format!("Math.fround({la} - {ra})"),
            BinOp::FMul => format!("Math.fround({la} * {ra})"),
            BinOp::FDiv => format!("Math.fround({la} / {ra})"),
            BinOp::FRem => format!("Math.fround({la} % {ra})"),

            BinOp::DAdd => format!("({la} + {ra})"),
            BinOp::DSub => format!("({la} - {ra})"),
            BinOp::DMul => format!("({la} * {ra})"),
            BinOp::DDiv => format!("({la} / {ra})"),
            BinOp::DRem => format!("({la} % {ra})"),

            BinOp::LCmp => {
                self.imports.use_jvm_val("longCompare");
                format!("longCompare({l}, {r})")
            }
            BinOp::FCmpL | BinOp::DCmpL => {
                self.imports.use_jvm_val("floatCompareL");
                format!("floatCompareL({l}, {r})")
            }
            BinOp::FCmpG | BinOp::DCmpG => {
                self.imports.use_jvm_val("floatCompareG");
                format!("floatCompareG({l}, {r})")
            }
        }
    }

    fn emit_unop(&mut self, op: UnOp, v: &str) -> String {
        let va = wrap_operand(v);
        match op {
            UnOp::INeg => format!("((-{va}) | 0)"),
            UnOp::LNeg => format!("BigInt.asIntN(64, -{va})"),
            UnOp::FNeg => format!("Math.fround(-{va})"),
            UnOp::DNeg => format!("(-{va})"),
            UnOp::I2L => format!("BigInt({v})"),
            UnOp::I2F => format!("Math.fround({v})"),
            UnOp::I2D => v.to_string(),
            UnOp::L2I => format!("Number(BigInt.asIntN(32, {v}))"),
            UnOp::L2F => format!("Math.fround(Number({v}))"),
            UnOp::L2D => format!("Number({v})"),
            UnOp::F2I | UnOp::D2I => {
                self.imports.use_jvm_val("doubleToInt");
                format!("doubleToInt({})", strip_outer_parens_safe(v))
            }
            UnOp::F2L | UnOp::D2L => {
                self.imports.use_jvm_val("doubleToLong");
                format!("doubleToLong({v})")
            }
            UnOp::F2D => v.to_string(),
            UnOp::D2F => format!("Math.fround({v})"),
            UnOp::I2B => format!("(({va} << 24) >> 24)"),
            UnOp::I2C => format!("({va} & 0xFFFF)"),
            UnOp::I2S => format!("(({va} << 16) >> 16)"),
        }
    }

    fn local_name(&self, lv: LocalVar) -> String {
        if let Some(n) = self.param_var_names.get(&lv) {
            return n.clone();
        }
        if let Some(n) = self.local_var_names.get(&lv) {
            return n.clone();
        }
        format!("var_{}_{:?}", lv.slot, lv.bucket)
    }

    fn local_type(&self, lv: LocalVar) -> IrType {
        for p in &self.ir.params {
            if p.slot == lv.slot && p.ir_type.bucket() == lv.bucket {
                return p.ir_type.clone();
            }
        }
        self.ir.locals.get(&lv).cloned().unwrap_or(match lv.bucket {
            TypeBucket::Int => IrType::Int,
            TypeBucket::Long => IrType::Long,
            TypeBucket::Float => IrType::Float,
            TypeBucket::Double => IrType::Double,
            TypeBucket::Ref => IrType::Ref("java/lang/Object".into()),
        })
    }
}

/// The bare `return;`s that only leave where the method ends anyway, which the emitter leaves
/// out as it does the method's own closing `return;`: the last statement of a `try`, a `catch`
/// or an `if` arm that is itself the last thing the method does (`try { ... } catch (e) {
/// log(); return; }`). Not in a `finally`, where `return;` also drops the exception in flight,
/// and not where it is all an `if` arm holds. The statements keep them, so what reads them
/// still sees a body that leaves (a caught exception is not live after such a `catch`).
fn returns_at_the_end(stmts: &[StructuredStmt], out: &mut HashSet<*const StructuredStmt>) {
    fn ending(body: &[StructuredStmt], keep_alone: bool, out: &mut HashSet<*const StructuredStmt>) {
        if let Some(last @ StructuredStmt::Return(None)) = body.last()
            && !(keep_alone && body.len() == 1)
        {
            out.insert(last);
        }
        returns_at_the_end(body, out);
    }
    let Some(last) = stmts
        .iter()
        .rev()
        .find(|s| !matches!(s, StructuredStmt::Return(None)))
    else {
        return;
    };
    match last {
        StructuredStmt::TryCatch { try_body, catches } => {
            ending(try_body, false, out);
            for c in catches {
                if c.catch_type.as_deref() != Some(lazarus_cfg::FINALLY_CATCH) {
                    ending(&c.body, false, out);
                }
            }
        }
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => {
            ending(then_body, true, out);
            ending(else_body, true, out);
        }
        _ => {}
    }
}

/// The counter and amount of a `for` step `i = (i + 32) | 0` whose test bounds `i` on the side it
/// moves (`i <= 384`, `i < n`; `i >= 0` going down): the step is written `i += 32`, without
/// `| 0`, as a `+ 1` step is written `i++`. A constant bound must leave room for the last step.
fn counting_step(cond: &IrCondition, step: &IrStmt) -> Option<(LocalVar, i32)> {
    let IrStmt::AssignLocal {
        dst,
        value: IrExpr::BinOp { op, lhs, rhs, .. },
    } = step
    else {
        return None;
    };
    let by = match (op, lhs.as_ref(), rhs.as_ref()) {
        (BinOp::IAdd, IrExpr::Local(l, _), IrExpr::IntConst(c))
        | (BinOp::IAdd, IrExpr::IntConst(c), IrExpr::Local(l, _))
            if l == dst =>
        {
            *c
        }
        (BinOp::ISub, IrExpr::Local(l, _), IrExpr::IntConst(c)) if l == dst => c.checked_neg()?,
        _ => return None,
    };
    let IrCondition::IntCmp { op, lhs, rhs } = cond else {
        return None;
    };
    // `i OP bound`, turned around when the counter is on the right
    let (op, bound) = match (lhs, rhs) {
        (IrExpr::Local(l, _), b) if l == dst => (*op, b),
        (b, IrExpr::Local(l, _)) if l == dst => (
            match op {
                CmpOp::Lt => CmpOp::Gt,
                CmpOp::Le => CmpOp::Ge,
                CmpOp::Gt => CmpOp::Lt,
                CmpOp::Ge => CmpOp::Le,
                other => *other,
            },
            b,
        ),
        _ => return None,
    };
    // the largest value the counter has before a step that the test lets through, moving `by`
    let last = |k: i32| match op {
        CmpOp::Lt if by > 0 => Some(i64::from(k) - 1),
        CmpOp::Le if by > 0 => Some(i64::from(k)),
        CmpOp::Gt if by < 0 => Some(i64::from(k) + 1),
        CmpOp::Ge if by < 0 => Some(i64::from(k)),
        _ => None,
    };
    let fits = match bound {
        IrExpr::IntConst(k) => last(*k).is_some_and(|v| i32::try_from(v + i64::from(by)).is_ok()),
        _ => last(0).is_some(),
    };
    (by != 0 && by != i32::MIN && fits).then_some((*dst, by))
}

fn stack_reg_name(reg: StackReg) -> String {
    let suffix = match reg.bucket {
        TypeBucket::Int => "i",
        TypeBucket::Long => "j",
        TypeBucket::Float => "f",
        TypeBucket::Double => "d",
        TypeBucket::Ref => "r",
    };
    format!("$s{}_{suffix}", reg.slot)
}

/// Whether a store needing no bounds check can be a plain `a[i] = v`: `boolean[]` keeps its helper,
/// which also normalises the value to 0 or 1.
fn raw_array_store(elem: &ArrayElemType) -> bool {
    !matches!(elem, ArrayElemType::Boolean)
}

/// Whether a load needing no bounds check can be a plain `a[i]`: object arrays keep their helper,
/// which reads a hole (a `new Array<T>(n)` not yet filled) as Java's `null` rather than `undefined`.
fn raw_array_load(elem: &ArrayElemType) -> bool {
    !matches!(
        elem,
        ArrayElemType::Boolean | ArrayElemType::Ref(_) | ArrayElemType::Array(_)
    )
}

fn array_at_helper(elem: &ArrayElemType) -> &'static str {
    match elem {
        ArrayElemType::Boolean => "arrayAtBool",
        ArrayElemType::Byte => "arrayAtI8",
        ArrayElemType::Short => "arrayAtI16",
        ArrayElemType::Char => "arrayAtU16",
        ArrayElemType::Int => "arrayAtI32",
        ArrayElemType::Long => "arrayAtB64",
        ArrayElemType::Float => "arrayAtF32",
        ArrayElemType::Double => "arrayAtF64",
        ArrayElemType::Ref(_) | ArrayElemType::Array(_) => "arrayAtObj",
    }
}

fn array_put_helper(elem: &ArrayElemType) -> &'static str {
    match elem {
        ArrayElemType::Boolean => "arrayPutBool",
        ArrayElemType::Byte => "arrayPutI8",
        ArrayElemType::Short => "arrayPutI16",
        ArrayElemType::Char => "arrayPutU16",
        ArrayElemType::Int => "arrayPutI32",
        ArrayElemType::Long => "arrayPutB64",
        ArrayElemType::Float => "arrayPutF32",
        ArrayElemType::Double => "arrayPutF64",
        ArrayElemType::Ref(_) | ArrayElemType::Array(_) => "arrayPutObj",
    }
}

fn multi_array_leaf_variant(elem: &ArrayElemType, dims: usize) -> &'static str {
    let mut cur = elem;
    for _ in 1..dims {
        match cur {
            ArrayElemType::Array(inner) => cur = inner,
            _ => return "Obj",
        }
    }
    match cur {
        ArrayElemType::Boolean => "Bool",
        ArrayElemType::Byte => "I8",
        ArrayElemType::Short => "I16",
        ArrayElemType::Char => "U16",
        ArrayElemType::Int => "I32",
        ArrayElemType::Long => "I64",
        ArrayElemType::Float => "F32",
        ArrayElemType::Double => "F64",
        ArrayElemType::Ref(_) | ArrayElemType::Array(_) => "Obj",
    }
}

fn non_null_class_ts(
    cls: &str,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    if cls == "java/lang/String" {
        return "string".to_string();
    }
    if cls == "java/lang/Object" {
        return "unknown".to_string();
    }
    if matches!(cls, COMPARABLE | COMPARATOR) {
        return comparison_type(cls, None, true, resolver, internal_classes, imports);
    }
    if internal_classes.contains(cls) {
        imports.use_internal_type(cls);
        resolver.classes[cls].ts_name.clone()
    } else {
        imports.use_jdk_type(cls);
        imports.jdk_symbol(cls)
    }
}

fn non_null_field_type_to_ts(
    ft: &FieldType,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    let raw = field_type_to_ts(ft, resolver, internal_classes, imports);
    raw.strip_suffix(" | null").unwrap_or(&raw).to_string()
}

fn compound_bitwise_op(op: BinOp) -> Option<&'static str> {
    match op {
        BinOp::IXor => Some("^="),
        BinOp::IOr => Some("|="),
        BinOp::IAnd => Some("&="),
        BinOp::IShl => Some("<<="),
        BinOp::IShr => Some(">>="),
        BinOp::IUShr => Some(">>>="),
        _ => None,
    }
}

fn field_type_to_ts(
    ft: &FieldType,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    match ft {
        FieldType::Base(BaseType::Boolean) => "boolean".to_string(),
        FieldType::Base(BaseType::Byte) => primitive_ts("byte", imports),
        FieldType::Base(BaseType::Short) => primitive_ts("short", imports),
        FieldType::Base(BaseType::Char) => primitive_ts("char", imports),
        FieldType::Base(BaseType::Int) => primitive_ts("int", imports),
        FieldType::Base(BaseType::Float) => primitive_ts("float", imports),
        FieldType::Base(BaseType::Double) => primitive_ts("double", imports),
        FieldType::Base(BaseType::Long) => primitive_ts("long", imports),
        FieldType::Object(cls) => {
            if cls == "java/lang/Object" {
                "unknown".to_string()
            } else {
                let inner = non_null_class_ts(cls, resolver, internal_classes, imports);
                format!("{inner} | null")
            }
        }
        FieldType::Array(inner) => {
            let elem = ArrayElemType::from_field_type(inner);
            array_type_to_ts(&elem, resolver, internal_classes, imports)
        }
    }
}

fn return_type_to_ts(
    rt: &ReturnType,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    match rt {
        ReturnType::Void => "void".to_string(),
        ReturnType::Type(ft) => field_type_to_ts(ft, resolver, internal_classes, imports),
    }
}

fn ir_type_to_ts(
    ty: &IrType,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    match ty {
        IrType::Int => primitive_ts("int", imports),
        IrType::Float => primitive_ts("float", imports),
        IrType::Double => primitive_ts("double", imports),
        IrType::Long => primitive_ts("long", imports),
        IrType::Void => "void".to_string(),
        IrType::Null => "unknown".to_string(),
        IrType::Ref(cls) | IrType::Uninitialized { class: cls, .. } => {
            if cls == "java/lang/Object" {
                "unknown".to_string()
            } else {
                let inner = non_null_class_ts(cls, resolver, internal_classes, imports);
                format!("{inner} | null")
            }
        }
        IrType::Array(elem) => array_type_to_ts(elem, resolver, internal_classes, imports),
    }
}

/// The JavaScript runtime class shared by newarray, instanceof and checkcast for a primitive array.
fn primitive_array_ctor(elem: &ArrayElemType) -> Option<&'static str> {
    match elem {
        ArrayElemType::Boolean => Some("Uint8Array"),
        ArrayElemType::Byte => Some("Int8Array"),
        ArrayElemType::Short => Some("Int16Array"),
        ArrayElemType::Char => Some("Uint16Array"),
        ArrayElemType::Int => Some("Int32Array"),
        ArrayElemType::Long => Some("BigInt64Array"),
        ArrayElemType::Float => Some("Float32Array"),
        ArrayElemType::Double => Some("Float64Array"),
        ArrayElemType::Ref(_) | ArrayElemType::Array(_) => None,
    }
}

fn array_type_to_ts(
    elem: &ArrayElemType,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    if let Some(ctor) = primitive_array_ctor(elem) {
        format!("{ctor} | null")
    } else {
        let inner = ir_type_to_ts(&elem.to_ir_type(), resolver, internal_classes, imports);
        format!("Array<{inner}> | null")
    }
}

fn default_value_for_field_type(ft: &FieldType) -> &'static str {
    match ft {
        FieldType::Base(BaseType::Boolean) => "false",
        FieldType::Base(BaseType::Long) => "0n",
        FieldType::Base(_) => "0",
        FieldType::Object(_) | FieldType::Array(_) => "null",
    }
}

/// An identifier, member chain, call or parenthesized group: an operand of `+` or `-` as it is.
fn is_primary_ts(s: &str) -> bool {
    let start = s.find('(').unwrap_or(s.len());
    if !s[..start]
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '.' | '!'))
        || s.is_empty()
        || s.starts_with('-')
    {
        return false;
    }
    if start == s.len() {
        return true;
    }
    // the group opened at `start` must close at the end
    let mut depth = 0i32;
    for (i, c) in s.char_indices().skip(start) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return i == s.len() - 1;
                }
            }
            _ => {}
        }
    }
    false
}

fn default_value_for_ir_type(ty: &IrType) -> &'static str {
    match ty {
        IrType::Int | IrType::Float | IrType::Double => "0",
        IrType::Long => "0n",
        _ => "null",
    }
}

/// Returns the set of internal class obfuscated names that belong to any circular value-import
/// cycle (Tarjan SCC of size > 1). Classes outside this set can be imported directly via relative
/// path without routing through `$internal`.
fn compute_cyclic_classes(
    emitted: &[(&str, &ResolvedClass, ImportCollector, String)],
) -> HashSet<String> {
    let mut adj: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (cls, _, imports, _) in emitted {
        let edges: Vec<&str> = imports.internal_values.iter().map(String::as_str).collect();
        adj.insert(*cls, edges);
    }

    struct State<'a> {
        index: usize,
        indices: HashMap<&'a str, usize>,
        lowlink: HashMap<&'a str, usize>,
        on_stack: HashSet<&'a str>,
        stack: Vec<&'a str>,
        cyclic: HashSet<String>,
    }

    fn strongconnect<'a>(v: &'a str, adj: &BTreeMap<&'a str, Vec<&'a str>>, st: &mut State<'a>) {
        st.indices.insert(v, st.index);
        st.lowlink.insert(v, st.index);
        st.index += 1;
        st.stack.push(v);
        st.on_stack.insert(v);

        if let Some(neighbors) = adj.get(v) {
            for &w in neighbors {
                if !adj.contains_key(w) {
                    continue;
                }
                if !st.indices.contains_key(w) {
                    strongconnect(w, adj, st);
                    let lw = st.lowlink[w];
                    let lv = st.lowlink[v];
                    if lw < lv {
                        st.lowlink.insert(v, lw);
                    }
                } else if st.on_stack.contains(w) {
                    let iw = st.indices[w];
                    let lv = st.lowlink[v];
                    if iw < lv {
                        st.lowlink.insert(v, iw);
                    }
                }
            }
        }

        if st.lowlink[v] == st.indices[v] {
            let mut comp = Vec::new();
            while let Some(w) = st.stack.pop() {
                st.on_stack.remove(w);
                comp.push(w);
                if w == v {
                    break;
                }
            }
            if comp.len() > 1 {
                for node in comp {
                    st.cyclic.insert(node.to_string());
                }
            }
        }
    }

    let mut st = State {
        index: 0,
        indices: HashMap::new(),
        lowlink: HashMap::new(),
        on_stack: HashSet::new(),
        stack: Vec::new(),
        cyclic: HashSet::new(),
    };
    for &v in adj.keys() {
        if !st.indices.contains_key(v) {
            strongconnect(v, &adj, &mut st);
        }
    }
    // Any class that transitively depends on a cyclic SCC must also route through `$internal`;
    // only classes whose entire transitive value-import cone is a pure DAG are safe to import directly.
    let mut changed = true;
    while changed {
        changed = false;
        for (&v, neighbors) in &adj {
            if !st.cyclic.contains(v) && neighbors.iter().any(|&w| st.cyclic.contains(w)) {
                st.cyclic.insert(v.to_string());
                changed = true;
            }
        }
    }
    st.cyclic
}

/// A JDK method whose overloads the runtime declares as one method, of which a client overrides
/// one. In JavaScript the override also receives calls meant for the other overload, so it takes
/// both parameter shapes and passes the other one to the runtime: RuneScape Classic's applet
/// overrides `createImage(int, int)` and still calls `createImage(ImageProducer)`.
struct JdkOverloadGuard {
    name: &'static str,
    /// The class of the other overload's single parameter.
    other_param_class: &'static str,
}

fn jdk_overload_guard(name: &str, desc: &str) -> Option<JdkOverloadGuard> {
    match (name, desc) {
        ("createImage", "(II)Ljava/awt/Image;") => Some(JdkOverloadGuard {
            name: "createImage",
            other_param_class: "java/awt/image/ImageProducer",
        }),
        _ => None,
    }
}

fn format_imports(
    imports: &ImportCollector,
    resolver: &NameResolver,
    self_mapped_path: &str,
    cyclic_classes: &HashSet<String>,
    async_iterator: bool,
    async_next: bool,
    async_factory: bool,
) -> String {
    let mut out = String::new();

    // 1. Vendored `src/std/jvm`
    let jvm_rel = relative_import_path(self_mapped_path, "std/jvm");
    if !imports.jvm_values.is_empty() {
        let syms: Vec<&str> = imports.jvm_values.iter().map(String::as_str).collect();
        let _ = writeln!(out, "import {{ {} }} from '{jvm_rel}';", syms.join(", "));
    }
    let jvm_type_only: Vec<&str> = imports
        .jvm_types
        .iter()
        .filter(|s| !imports.jvm_values.contains(*s))
        .map(String::as_str)
        .collect();
    if !jvm_type_only.is_empty() {
        let _ = writeln!(
            out,
            "import type {{ {} }} from '{jvm_rel}';",
            jvm_type_only.join(", ")
        );
    }

    // 2. Direct per-class vendored Java/JOGL shims (`./std/java/...`, `../std/javax/...`, etc.)
    for internal in &imports.ext_values {
        let export_name = jdk_export_name(internal);
        let local_name = imports.jdk_symbol(internal);
        let subpath = jdk_module_subpath(internal);
        let rel = relative_import_path(self_mapped_path, &format!("std/{subpath}"));
        if export_name == local_name {
            let _ = writeln!(out, "import {{ {export_name} }} from '{rel}';");
        } else {
            let _ = writeln!(
                out,
                "import {{ {export_name} as {local_name} }} from '{rel}';"
            );
        }
    }
    for internal in &imports.ext_types {
        if imports.ext_values.contains(internal) {
            continue;
        }
        // An iterator class's own module can iterate other, synchronous Iterables: only a
        // factory of suspending iterators declares Iterable with an async next.
        let export_name = match (internal.as_str(), async_iterator, async_next, async_factory) {
            ("java/lang/Iterable", true, _, true) => "MaybeAsyncIterableWithAsyncNext".into(),
            ("java/lang/Iterable", false, _, true) => "IterableWithAsyncNext".into(),
            ("java/lang/Iterable", true, _, false) => "MaybeAsyncIterable".into(),
            ("java/util/Iterator", _, true, _) => "MaybeAsyncIterator".into(),
            _ => jdk_export_name(internal),
        };
        let local_name = imports.jdk_symbol(internal);
        let subpath = jdk_module_subpath(internal);
        let rel = relative_import_path(self_mapped_path, &format!("std/{subpath}"));
        if export_name == local_name {
            let _ = writeln!(out, "import type {{ {export_name} }} from '{rel}';");
        } else {
            let _ = writeln!(
                out,
                "import type {{ {export_name} as {local_name} }} from '{rel}';"
            );
        }
    }

    // 2b. The vendored WASM kernels' wrappers (`src/std/natives/<kernel>`), each imported directly
    // so unused WASM modules are never pulled in.
    for sym in &imports.wasm_values {
        let sub = match sym.as_str() {
            "Bzip2Wasm" => "std/natives/bzip2",
            "InflateWasm" => "std/natives/inflate",
            "TinyMidiWasm" => "std/natives/midi",
            "WhirlpoolWasm" => "std/natives/whirlpool",
            _ => continue,
        };
        let wasm_rel = relative_import_path(self_mapped_path, sub);
        let _ = writeln!(out, "import {{ {sym} }} from '{wasm_rel}';");
    }

    // 2c. The JNI bridge, imported directly so only clients with native methods vendor it.
    if !imports.jni_values.is_empty() {
        let syms: Vec<&str> = imports.jni_values.iter().map(String::as_str).collect();
        let jni_rel = relative_import_path(self_mapped_path, "std/jvm/jni");
        let _ = writeln!(out, "import {{ {} }} from '{jni_rel}';", syms.join(", "));
    }

    // 3. Internal classes: acyclic dependencies import directly by relative path (e.g. `./Pix2D`),
    // while classes inside circular value-import cycles route through the topologically-ordered
    // `$internal` barrel so every superclass evaluates before any subclass under ESM.
    if !imports.internal_values.is_empty() {
        let mut direct_vals: Vec<(&str, String)> = Vec::new();
        let mut cyclic_syms: Vec<&str> = Vec::new();
        for obf in &imports.internal_values {
            if let Some(rc) = resolver.classes.get(obf) {
                if cyclic_classes.contains(obf) {
                    cyclic_syms.push(rc.ts_name.as_str());
                } else {
                    let rel = relative_import_path(self_mapped_path, &rc.mapped_path);
                    direct_vals.push((rc.ts_name.as_str(), rel));
                }
            }
        }
        direct_vals.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(b.0)));
        for (sym, rel) in direct_vals {
            let _ = writeln!(out, "import {{ {sym} }} from '{rel}';");
        }
        cyclic_syms.sort_unstable();
        if !cyclic_syms.is_empty() {
            // Both spellings resolve to the same ordered index, including across cycles.
            let directory = relative_import_path(self_mapped_path, "");
            let path = if directory.len() > CLIENT_PACKAGE_IMPORT.len() {
                CLIENT_PACKAGE_IMPORT
            } else {
                &directory
            };
            let _ = writeln!(
                out,
                "import {{ {} }} from '{path}';",
                cyclic_syms.join(", ")
            );
        }
    }
    for obf in &imports.internal_types {
        if imports.internal_values.contains(obf) {
            continue;
        }
        if let Some(rc) = resolver.classes.get(obf) {
            let rel = relative_import_path(self_mapped_path, &rc.mapped_path);
            let _ = writeln!(out, "import type {{ {} }} from '{rel}';", rc.ts_name);
        }
    }

    out
}

/// Paths are relative to `src/`. An empty target imports its directory index.
fn relative_import_path(from_path: &str, to_path: &str) -> String {
    let from_parts: Vec<&str> = from_path.split('/').collect();
    let to_parts: Vec<&str> = to_path.split('/').collect();
    let from_dir = &from_parts[..from_parts.len().saturating_sub(1)];
    let to_dir = &to_parts[..to_parts.len().saturating_sub(1)];
    let to_file = to_parts.last().copied().unwrap_or(to_path);

    let mut common = 0;
    while common < from_dir.len() && common < to_dir.len() && from_dir[common] == to_dir[common] {
        common += 1;
    }

    let mut segs = Vec::new();
    for _ in common..from_dir.len() {
        segs.push("..");
    }
    if segs.is_empty() {
        segs.push(".");
    }
    for &p in &to_dir[common..] {
        segs.push(p);
    }
    if !to_file.is_empty() {
        segs.push(to_file);
    }
    segs.join("/")
}

#[cfg(test)]
mod import_tests {
    use super::*;

    #[test]
    fn iterable_import_retains_element_types_with_sync_or_suspending_factories() {
        let resolver = NameResolver::default();
        let cyclic = HashSet::new();
        let mut imports = ImportCollector::default();
        imports.use_jdk_type("java/lang/Iterable");
        assert_eq!(
            format_imports(&imports, &resolver, "Reader", &cyclic, false, false, false),
            "import type { Iterable } from './std/java/lang/Iterable';\n"
        );
        assert_eq!(
            format_imports(&imports, &resolver, "Reader", &cyclic, true, false, false),
            "import type { MaybeAsyncIterable as Iterable } from './std/java/lang/Iterable';\n"
        );
        assert_eq!(
            format_imports(&imports, &resolver, "Reader", &cyclic, false, true, true),
            "import type { IterableWithAsyncNext as Iterable } from './std/java/lang/Iterable';\n"
        );
        // A suspending iterator's own module can still loop over a synchronous Iterable.
        imports.use_jdk_type("java/util/Iterator");
        assert_eq!(
            format_imports(&imports, &resolver, "Cursor", &cyclic, false, true, false),
            "import type { Iterable } from './std/java/lang/Iterable';\n\
             import type { MaybeAsyncIterator as Iterator } from './std/java/util/Iterator';\n"
        );
    }

    #[test]
    fn cyclic_imports_use_the_shorter_path_to_the_ordered_index() {
        let mut resolver = NameResolver::default();
        resolver.classes.insert(
            "c".into(),
            ResolvedClass {
                obf_name: "c".into(),
                mapped_path: "game/Client".into(),
                ts_name: "Client".into(),
                provenance: "obf: c".into(),
            },
        );
        let imports = ImportCollector {
            internal_values: BTreeSet::from(["c".into()]),
            ..Default::default()
        };
        let cyclic = HashSet::from(["c".into()]);
        for (module, directory) in [
            ("Boot", "."),
            ("game/Map", ".."),
            ("game/scene/Entity", "../.."),
            ("game/scene/actors/Player", "#client"),
        ] {
            assert_eq!(
                format_imports(&imports, &resolver, module, &cyclic, false, false, false),
                format!("import {{ Client }} from '{directory}';\n")
            );
        }
        assert_eq!(
            format_imports(
                &imports,
                &resolver,
                "game/Map",
                &HashSet::new(),
                false,
                false,
                false
            ),
            "import { Client } from './Client';\n"
        );
    }
}

fn collect_temps_in_stmts(stmts: &[StructuredStmt], out: &mut BTreeMap<u32, IrType>) {
    for st in stmts {
        match st {
            StructuredStmt::Ir(IrStmt::AssignTemp { id, ty, .. }) => {
                out.entry(*id).or_insert_with(|| ty.clone());
            }
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_temps_in_stmts(then_body, out);
                collect_temps_in_stmts(else_body, out);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                collect_temps_in_stmts(body, out);
            }
            StructuredStmt::Labeled { body, .. } => {
                collect_temps_in_stmts(std::slice::from_ref(body.as_ref()), out);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                collect_temps_in_stmts(try_body, out);
                for c in catches {
                    collect_temps_in_stmts(&c.body, out);
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    collect_temps_in_stmts(b, out);
                }
                collect_temps_in_stmts(default, out);
            }
            StructuredStmt::Dispatch { cases, .. } => {
                for c in cases {
                    for ir_st in &c.stmts {
                        if let IrStmt::AssignTemp { id, ty, .. } = ir_st {
                            out.entry(*id).or_insert_with(|| ty.clone());
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn definitely_terminates(stmts: &[StructuredStmt]) -> bool {
    let Some(last) = stmts.last() else {
        return false;
    };
    match last {
        StructuredStmt::Return(_)
        | StructuredStmt::ReturnBool(_)
        | StructuredStmt::Throw(_)
        | StructuredStmt::Break
        | StructuredStmt::BreakLabel(_)
        | StructuredStmt::Continue
        | StructuredStmt::ContinueLabel(_)
        | StructuredStmt::Dispatch { .. } => true,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => {
            !else_body.is_empty()
                && definitely_terminates(then_body)
                && definitely_terminates(else_body)
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            definitely_terminates(try_body)
                && catches.iter().all(|c| definitely_terminates(&c.body))
        }
        StructuredStmt::Loop { body } => !has_break_at_depth0(body),
        StructuredStmt::Block(body) => definitely_terminates(body),
        StructuredStmt::Labeled { label, body } => match body.as_ref() {
            StructuredStmt::Loop { body } => {
                !has_break_at_depth0(body) && !has_break_label(body, *label)
            }
            StructuredStmt::Block(body) => {
                definitely_terminates(body) && !has_break_label(body, *label)
            }
            _ => false,
        },
        _ => false,
    }
}

fn has_break_label(stmts: &[StructuredStmt], target_label: u32) -> bool {
    for s in stmts {
        match s {
            StructuredStmt::BreakLabel(l) if *l == target_label => return true,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if has_break_label(then_body, target_label)
                    || has_break_label(else_body, target_label)
                {
                    return true;
                }
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                if has_break_label(body, target_label) {
                    return true;
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                if has_break_label(std::slice::from_ref(body.as_ref()), target_label) {
                    return true;
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                if cases.iter().any(|(_, b)| has_break_label(b, target_label))
                    || has_break_label(default, target_label)
                {
                    return true;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if has_break_label(try_body, target_label)
                    || catches
                        .iter()
                        .any(|c| has_break_label(&c.body, target_label))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn has_break_at_depth0(stmts: &[StructuredStmt]) -> bool {
    for s in stmts {
        match s {
            StructuredStmt::Break => return true,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if has_break_at_depth0(then_body) || has_break_at_depth0(else_body) {
                    return true;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if has_break_at_depth0(try_body)
                    || catches.iter().any(|c| has_break_at_depth0(&c.body))
                {
                    return true;
                }
            }
            StructuredStmt::Block(body) => {
                if has_break_at_depth0(body) {
                    return true;
                }
            }
            StructuredStmt::Labeled { body, .. }
                if !matches!(
                    body.as_ref(),
                    StructuredStmt::While { .. }
                        | StructuredStmt::For { .. }
                        | StructuredStmt::DoWhile { .. }
                        | StructuredStmt::Loop { .. }
                        | StructuredStmt::Switch { .. }
                ) =>
            {
                if has_break_at_depth0(std::slice::from_ref(body.as_ref())) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Strips redundant outer parentheses unless the inner expression contains a top-level comma
/// operator (such as `(Class.$clinit(), Class.field)` inside an argument list).
fn strip_outer_parens_safe(s: &str) -> &str {
    let mut cur = s.trim();
    while cur.starts_with('(') && cur.ends_with(')') && has_matching_outer_parens(cur) {
        let inner = &cur[1..cur.len() - 1];
        if has_top_level_comma(inner) {
            break;
        }
        cur = inner;
    }
    cur
}

fn has_top_level_comma(s: &str) -> bool {
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for b in s.bytes() {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'\'' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'\'' => in_str = true,
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b',' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

/// Analyzes a structured method body to determine:
/// 1. `for_locals`: non-param locals only used inside `for (let x = ...; ...)` loops they initialize.
/// 2. `inline_locals`: non-param locals whose entire lifetime lives in a single block starting with
///    an `AssignLocal` (`true` -> `const`, `false` -> `let`).
/// 3. `inline_temps`: single-def `$tN` temps whose entire lifetime lives in a single block starting
///    with `AssignTemp` (`const $tN = ...;`).
/// Finds single-def local object arrays (`arr = new Array<T>(len)`) that are immediately and
/// unconditionally populated for every index `0..len-1` with a non-null `T` in a `for` loop,
/// and never receive a potentially-null `ArrayStore` anywhere in the method.
fn find_non_null_elem_local_arrays(
    stmts: &[StructuredStmt],
    non_null_sigs: &NonNullSigs,
    nn_params: &HashSet<LocalVar>,
) -> HashSet<LocalVar> {
    let mut local_writes: BTreeMap<LocalVar, usize> = BTreeMap::new();
    count_refs_stmts(
        stmts,
        &mut BTreeMap::new(),
        &mut local_writes,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
    );

    let mut bad_stores: HashSet<LocalVar> = HashSet::new();
    collect_nullable_array_stores(stmts, non_null_sigs, nn_params, &mut bad_stores);

    let mut result = HashSet::new();
    scan_dense_nn_arrays(
        stmts,
        &local_writes,
        &bad_stores,
        non_null_sigs,
        nn_params,
        &mut result,
    );
    result
}

fn expr_is_statically_nn(
    e: &IrExpr,
    non_null_sigs: &NonNullSigs,
    nn_params: &HashSet<LocalVar>,
) -> bool {
    match e {
        IrExpr::This(_)
        | IrExpr::Alloc(_)
        | IrExpr::NewExternal { .. }
        | IrExpr::NewObject { .. }
        | IrExpr::NewArray { .. }
        | IrExpr::ArrayInit { .. }
        | IrExpr::MultiANewArray { .. }
        | IrExpr::StringConst(_)
        | IrExpr::StringConcat(_)
        | IrExpr::ClassConst(_) => true,
        IrExpr::Local(lv, _) => nn_params.contains(lv),
        IrExpr::GetStatic { field, .. } => {
            (field.owner == "java/lang/System" && field.name == "out")
                || non_null_sigs.non_null_fields.contains(&(
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                ))
        }
        IrExpr::GetField { field, .. } => non_null_sigs.non_null_fields.contains(&(
            field.owner.clone(),
            field.name.clone(),
            field.descriptor.clone(),
        )),
        IrExpr::Invoke { method, .. } => {
            is_known_non_null_jdk_method(&method.owner, &method.name)
                || non_null_sigs.non_null_returns.contains(&(
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                ))
        }
        IrExpr::Ternary {
            then_expr,
            else_expr,
            ..
        } => {
            expr_is_statically_nn(then_expr, non_null_sigs, nn_params)
                && expr_is_statically_nn(else_expr, non_null_sigs, nn_params)
        }
        _ => false,
    }
}

/// Locals an array store writes an element into.
fn stored_arrays(stmts: &[StructuredStmt]) -> HashSet<LocalVar> {
    fn ir(st: &IrStmt, out: &mut HashSet<LocalVar>) {
        if let IrStmt::ArrayStore {
            array: IrExpr::Local(lv, _),
            ..
        } = st
        {
            out.insert(*lv);
        }
    }
    fn walk(stmts: &[StructuredStmt], out: &mut HashSet<LocalVar>) {
        for s in stmts {
            match s {
                StructuredStmt::Ir(st) => ir(st, out),
                StructuredStmt::If {
                    then_body,
                    else_body,
                    ..
                } => {
                    walk(then_body, out);
                    walk(else_body, out);
                }
                StructuredStmt::For {
                    init, step, body, ..
                } => {
                    for st in init.iter().chain(step) {
                        ir(st, out);
                    }
                    walk(body, out);
                }
                StructuredStmt::While { body, .. }
                | StructuredStmt::DoWhile { body, .. }
                | StructuredStmt::Loop { body }
                | StructuredStmt::Block(body) => walk(body, out),
                StructuredStmt::Labeled { body, .. } => {
                    walk(std::slice::from_ref(body.as_ref()), out)
                }
                StructuredStmt::Switch { cases, default, .. } => {
                    for (_, b) in cases {
                        walk(b, out);
                    }
                    walk(default, out);
                }
                StructuredStmt::TryCatch { try_body, catches } => {
                    walk(try_body, out);
                    for c in catches {
                        walk(&c.body, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = HashSet::new();
    walk(stmts, &mut out);
    out
}

fn collect_nullable_array_stores(
    stmts: &[StructuredStmt],
    non_null_sigs: &NonNullSigs,
    nn_params: &HashSet<LocalVar>,
    bad: &mut HashSet<LocalVar>,
) {
    for s in stmts {
        match s {
            StructuredStmt::Ir(IrStmt::ArrayStore {
                array: IrExpr::Local(lv, _),
                value,
                ..
            }) => {
                if !expr_is_statically_nn(value, non_null_sigs, nn_params) {
                    bad.insert(*lv);
                }
            }
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_nullable_array_stores(then_body, non_null_sigs, nn_params, bad);
                collect_nullable_array_stores(else_body, non_null_sigs, nn_params, bad);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                collect_nullable_array_stores(body, non_null_sigs, nn_params, bad);
            }
            StructuredStmt::Labeled { body, .. } => {
                collect_nullable_array_stores(
                    std::slice::from_ref(body.as_ref()),
                    non_null_sigs,
                    nn_params,
                    bad,
                );
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    collect_nullable_array_stores(b, non_null_sigs, nn_params, bad);
                }
                collect_nullable_array_stores(default, non_null_sigs, nn_params, bad);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                collect_nullable_array_stores(try_body, non_null_sigs, nn_params, bad);
                for c in catches {
                    collect_nullable_array_stores(&c.body, non_null_sigs, nn_params, bad);
                }
            }
            _ => {}
        }
    }
}

fn scan_dense_nn_arrays(
    stmts: &[StructuredStmt],
    local_writes: &BTreeMap<LocalVar, usize>,
    bad_stores: &HashSet<LocalVar>,
    non_null_sigs: &NonNullSigs,
    nn_params: &HashSet<LocalVar>,
    out: &mut HashSet<LocalVar>,
) {
    for (idx, s) in stmts.iter().enumerate() {
        if idx + 1 < stmts.len()
            && let StructuredStmt::Ir(IrStmt::AssignLocal {
                dst,
                value:
                    IrExpr::NewArray {
                        elem: ArrayElemType::Ref(cls),
                        length,
                    },
            }) = s
            && cls != "java/lang/Object"
            && local_writes.get(dst).copied().unwrap_or(0) == 1
            && !bad_stores.contains(dst)
            && let StructuredStmt::For {
                init: Some(init_stmt),
                cond,
                step: Some(step_stmt),
                body,
            } = &stmts[idx + 1]
            && let IrStmt::AssignLocal {
                dst: idx_var,
                value: IrExpr::IntConst(0),
            } = init_stmt.as_ref()
            && let IrCondition::IntCmp {
                op: CmpOp::Lt,
                lhs: IrExpr::Local(c_var, _),
                rhs: bound,
            } = cond
            && c_var == idx_var
            && (bound == length.as_ref()
                || matches!(
                    bound,
                    IrExpr::ArrayLength(inner) if matches!(inner.as_ref(), IrExpr::Local(a, _) if a == dst)
                ))
            && let IrStmt::AssignLocal {
                dst: s_var,
                value:
                    IrExpr::BinOp {
                        op: BinOp::IAdd,
                        lhs,
                        rhs,
                        ..
                    },
            } = step_stmt.as_ref()
            && s_var == idx_var
            && matches!(
                (lhs.as_ref(), rhs.as_ref()),
                (IrExpr::Local(l, _), IrExpr::IntConst(1))
                    | (IrExpr::IntConst(1), IrExpr::Local(l, _))
                    if l == idx_var
            )
        {
            // Verify `body` unconditionally stores a non-null element at `dst[idx_var]` before any jump
            let mut fills_slot = false;
            for bs in body {
                match bs {
                    StructuredStmt::Ir(IrStmt::ArrayStore {
                        array: IrExpr::Local(arr, _),
                        index: IrExpr::Local(iv, _),
                        value,
                        ..
                    }) if arr == dst
                        && iv == idx_var
                        && expr_is_statically_nn(value, non_null_sigs, nn_params) =>
                    {
                        fills_slot = true;
                        break;
                    }
                    StructuredStmt::Ir(_) => {}
                    _ => break,
                }
            }
            if fills_slot {
                out.insert(*dst);
            }
        }

        match s {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                scan_dense_nn_arrays(
                    then_body,
                    local_writes,
                    bad_stores,
                    non_null_sigs,
                    nn_params,
                    out,
                );
                scan_dense_nn_arrays(
                    else_body,
                    local_writes,
                    bad_stores,
                    non_null_sigs,
                    nn_params,
                    out,
                );
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                scan_dense_nn_arrays(
                    body,
                    local_writes,
                    bad_stores,
                    non_null_sigs,
                    nn_params,
                    out,
                );
            }
            StructuredStmt::Labeled { body, .. } => {
                scan_dense_nn_arrays(
                    std::slice::from_ref(body.as_ref()),
                    local_writes,
                    bad_stores,
                    non_null_sigs,
                    nn_params,
                    out,
                );
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    scan_dense_nn_arrays(
                        b,
                        local_writes,
                        bad_stores,
                        non_null_sigs,
                        nn_params,
                        out,
                    );
                }
                scan_dense_nn_arrays(
                    default,
                    local_writes,
                    bad_stores,
                    non_null_sigs,
                    nn_params,
                    out,
                );
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                scan_dense_nn_arrays(
                    try_body,
                    local_writes,
                    bad_stores,
                    non_null_sigs,
                    nn_params,
                    out,
                );
                for c in catches {
                    scan_dense_nn_arrays(
                        &c.body,
                        local_writes,
                        bad_stores,
                        non_null_sigs,
                        nn_params,
                        out,
                    );
                }
            }
            _ => {}
        }
    }
}

/// Single-def temps declared where they are assigned (`const $tN = ...;`): those whose every use
/// lies in the block holding their one assignment, after it.
fn find_inline_temps(stmts: &[StructuredStmt]) -> HashSet<u32> {
    let mut total_refs = BTreeMap::new();
    let mut total_writes = BTreeMap::new();
    count_refs_stmts(
        stmts,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut total_refs,
        &mut total_writes,
    );
    let mut inline = HashSet::new();
    find_inline_temps_in_block(stmts, &total_refs, &total_writes, &mut inline);
    inline
}

fn find_inline_temps_in_block(
    stmts: &[StructuredStmt],
    total_refs: &BTreeMap<u32, usize>,
    total_writes: &BTreeMap<u32, usize>,
    inline: &mut HashSet<u32>,
) {
    let mut blk_refs = BTreeMap::new();
    count_refs_stmts(
        stmts,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut blk_refs,
        &mut BTreeMap::new(),
    );
    // a temp whose first reference in this block assigns it, with every reference here
    let mut seen: HashSet<u32> = HashSet::new();
    for s in stmts {
        if let StructuredStmt::Ir(IrStmt::AssignTemp { id, value, .. }) = s
            && !seen.contains(id)
            && total_writes.get(id) == Some(&1)
            && blk_refs.get(id) == total_refs.get(id)
        {
            let mut value_temps = BTreeMap::new();
            count_refs_expr(
                value,
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
                &mut value_temps,
            );
            if !value_temps.contains_key(id) {
                inline.insert(*id);
            }
        }
        let mut s_temps = BTreeMap::new();
        count_refs_stmt_single(
            s,
            &mut BTreeMap::new(),
            &mut BTreeMap::new(),
            &mut s_temps,
            &mut BTreeMap::new(),
        );
        seen.extend(s_temps.keys().copied());

        let mut inner = |body: &[StructuredStmt]| {
            find_inline_temps_in_block(body, total_refs, total_writes, inline);
        };
        match s {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                inner(then_body);
                inner(else_body);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => inner(body),
            StructuredStmt::Labeled { body, .. } => inner(std::slice::from_ref(body.as_ref())),
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    inner(b);
                }
                inner(default);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                inner(try_body);
                for c in catches {
                    inner(&c.body);
                }
            }
            _ => {}
        }
    }
}

fn count_refs_stmts(
    stmts: &[StructuredStmt],
    l_refs: &mut BTreeMap<LocalVar, usize>,
    l_writes: &mut BTreeMap<LocalVar, usize>,
    t_refs: &mut BTreeMap<u32, usize>,
    t_writes: &mut BTreeMap<u32, usize>,
) {
    for s in stmts {
        count_refs_stmt_single(s, l_refs, l_writes, t_refs, t_writes);
    }
}

fn count_refs_stmt_single(
    s: &StructuredStmt,
    l_refs: &mut BTreeMap<LocalVar, usize>,
    l_writes: &mut BTreeMap<LocalVar, usize>,
    t_refs: &mut BTreeMap<u32, usize>,
    t_writes: &mut BTreeMap<u32, usize>,
) {
    match s {
        StructuredStmt::Ir(st) => count_refs_ir(st, l_refs, l_writes, t_refs, t_writes),
        StructuredStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            count_refs_cond(cond, l_refs, l_writes, t_refs);
            count_refs_stmts(then_body, l_refs, l_writes, t_refs, t_writes);
            count_refs_stmts(else_body, l_refs, l_writes, t_refs, t_writes);
        }
        StructuredStmt::While { cond, body } | StructuredStmt::DoWhile { body, cond } => {
            count_refs_cond(cond, l_refs, l_writes, t_refs);
            count_refs_stmts(body, l_refs, l_writes, t_refs, t_writes);
        }
        StructuredStmt::For {
            init,
            cond,
            step,
            body,
        } => {
            if let Some(st) = init {
                count_refs_ir(st, l_refs, l_writes, t_refs, t_writes);
            }
            count_refs_cond(cond, l_refs, l_writes, t_refs);
            if let Some(st) = step {
                count_refs_ir(st, l_refs, l_writes, t_refs, t_writes);
            }
            count_refs_stmts(body, l_refs, l_writes, t_refs, t_writes);
        }
        StructuredStmt::Loop { body } | StructuredStmt::Block(body) => {
            count_refs_stmts(body, l_refs, l_writes, t_refs, t_writes)
        }
        StructuredStmt::Labeled { body, .. } => {
            count_refs_stmt_single(body, l_refs, l_writes, t_refs, t_writes)
        }
        StructuredStmt::Switch {
            expr,
            cases,
            default,
        } => {
            count_refs_expr(expr, l_refs, l_writes, t_refs);
            for (_, b) in cases {
                count_refs_stmts(b, l_refs, l_writes, t_refs, t_writes);
            }
            count_refs_stmts(default, l_refs, l_writes, t_refs, t_writes);
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            count_refs_stmts(try_body, l_refs, l_writes, t_refs, t_writes);
            for c in catches {
                count_refs_stmts(&c.body, l_refs, l_writes, t_refs, t_writes);
            }
        }
        StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => {
            count_refs_expr(e, l_refs, l_writes, t_refs);
        }
        StructuredStmt::ReturnBool(c) => count_refs_cond(c, l_refs, l_writes, t_refs),
        _ => {}
    }
}

fn count_refs_ir(
    st: &IrStmt,
    l_refs: &mut BTreeMap<LocalVar, usize>,
    l_writes: &mut BTreeMap<LocalVar, usize>,
    t_refs: &mut BTreeMap<u32, usize>,
    t_writes: &mut BTreeMap<u32, usize>,
) {
    match st {
        IrStmt::AssignLocal { dst, value } => {
            *l_refs.entry(*dst).or_default() += 1;
            *l_writes.entry(*dst).or_default() += 1;
            count_refs_expr(value, l_refs, l_writes, t_refs);
        }
        IrStmt::AssignTemp { id, value, .. } => {
            *t_refs.entry(*id).or_default() += 1;
            *t_writes.entry(*id).or_default() += 1;
            count_refs_expr(value, l_refs, l_writes, t_refs);
        }
        IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => count_refs_expr(value, l_refs, l_writes, t_refs),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            count_refs_expr(array, l_refs, l_writes, t_refs);
            count_refs_expr(index, l_refs, l_writes, t_refs);
            count_refs_expr(value, l_refs, l_writes, t_refs);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            count_refs_expr(receiver, l_refs, l_writes, t_refs);
            count_refs_expr(value, l_refs, l_writes, t_refs);
        }
    }
}

fn count_refs_cond(
    c: &IrCondition,
    l_refs: &mut BTreeMap<LocalVar, usize>,
    l_writes: &mut BTreeMap<LocalVar, usize>,
    t_refs: &mut BTreeMap<u32, usize>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            count_refs_expr(lhs, l_refs, l_writes, t_refs);
            count_refs_expr(rhs, l_refs, l_writes, t_refs);
        }
        IrCondition::IsNull { expr, .. } => count_refs_expr(expr, l_refs, l_writes, t_refs),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            count_refs_cond(a, l_refs, l_writes, t_refs);
            count_refs_cond(b, l_refs, l_writes, t_refs);
        }
    }
}

fn count_refs_expr(
    e: &IrExpr,
    l_refs: &mut BTreeMap<LocalVar, usize>,
    l_writes: &mut BTreeMap<LocalVar, usize>,
    t_refs: &mut BTreeMap<u32, usize>,
) {
    match e {
        IrExpr::Local(lv, _) => *l_refs.entry(*lv).or_default() += 1,
        IrExpr::PostIncLocal { var, .. } => {
            // The previous value is both read and overwritten.
            *l_refs.entry(*var).or_default() += 2;
            *l_writes.entry(*var).or_default() += 1;
        }
        IrExpr::Temp(id, _) => *t_refs.entry(*id).or_default() += 1,
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            count_refs_expr(lhs, l_refs, l_writes, t_refs);
            count_refs_expr(rhs, l_refs, l_writes, t_refs);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            count_refs_expr(operand, l_refs, l_writes, t_refs)
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                count_refs_expr(r, l_refs, l_writes, t_refs);
            }
            for a in args {
                count_refs_expr(a, l_refs, l_writes, t_refs);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                count_refs_expr(a, l_refs, l_writes, t_refs);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            count_refs_cond(cond, l_refs, l_writes, t_refs);
            count_refs_expr(then_expr, l_refs, l_writes, t_refs);
            count_refs_expr(else_expr, l_refs, l_writes, t_refs);
        }
        _ => {}
    }
}

/// Drops a leading discarded exception pop (`$s0_r;` as `StructuredStmt::Ir(IrStmt::Expr(StackReg))`)
/// from a catch block body so empty catch handlers render cleanly as `catch {}`.
fn strip_discarded_ex_stmt(body: &[StructuredStmt], ex_reg: StackReg) -> &[StructuredStmt] {
    if let Some(StructuredStmt::Ir(IrStmt::Expr(IrExpr::StackReg(r, _)))) = body.first()
        && *r == ex_reg
    {
        return &body[1..];
    }
    body
}

/// If a catch body starts with `dst = $s0_r` and `$s0_r` is not referenced anywhere in the rest
/// of the catch body, returns that statement and the rest so the emitter can bind `dst` directly from
/// `$ex` without declaring or assigning `$s0_r`.
fn extract_direct_catch_local(
    body: &[StructuredStmt],
    ex_reg: StackReg,
) -> Option<(&IrStmt, &[StructuredStmt])> {
    if let Some(StructuredStmt::Ir(
        bind @ IrStmt::AssignLocal {
            value: IrExpr::StackReg(r, _),
            ..
        },
    )) = body.first()
        && *r == ex_reg
        && !uses_stack_reg_in_stmts(&body[1..], ex_reg)
    {
        return Some((bind, &body[1..]));
    }
    None
}

/// Wraps `s` in `(...)` if it is not safe as the base of a postfix `.prop` or `!` operator.
fn wrap_for_postfix(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return "()".to_string();
    }
    if trimmed.starts_with('(') && trimmed.ends_with(')') && has_matching_outer_parens(trimmed) {
        return trimmed.to_string();
    }
    if is_atomic_postfix_expr(trimmed) {
        return trimmed.to_string();
    }
    format!("({trimmed})")
}

/// Returns true for identifiers, member chains (`this.field_1`, `a.b!.c`), and direct calls
/// (`arrayAtObj(a, i)`, `JSystem.out`) that have highest postfix/call precedence in JS/TS.
fn is_atomic_postfix_expr(s: &str) -> bool {
    if s.starts_with("new ") || s.starts_with("await ") || s.starts_with("void ") {
        return false;
    }
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    if !(bytes[0].is_ascii_alphabetic() || bytes[0] == b'_' || bytes[0] == b'$') {
        return false;
    }
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    for &b in bytes {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'\'' {
                in_str = false;
            }
            continue;
        }
        if depth > 0 {
            if b == b'\'' {
                in_str = true;
            } else if b == b'(' || b == b'[' {
                depth += 1;
            } else if b == b')' || b == b']' {
                depth -= 1;
            }
            continue;
        }
        match b {
            b'(' | b'[' => depth += 1,
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'$' | b'.' | b'!' => {}
            _ => return false,
        }
    }
    depth == 0 && !in_str
}

/// Returns `s` as-is if it is already an atomic operand (identifier, member access, call, literal,
/// or already parenthesized), otherwise wraps it in `(...)` for safe operator precedence.
/// An `int` used as a bit mask: hex past single digits, and the complement of a low mask as
/// `~0x7f` (`-128`). Values with few bits set stay plain hex (`0xff000000`).
/// The int operator whose result is the low 32 bits of the long operator's.
fn int_op_of_long(op: BinOp) -> Option<BinOp> {
    Some(match op {
        BinOp::LAnd => BinOp::IAnd,
        BinOp::LOr => BinOp::IOr,
        BinOp::LXor => BinOp::IXor,
        BinOp::LAdd => BinOp::IAdd,
        BinOp::LSub => BinOp::ISub,
        BinOp::LMul => BinOp::IMul,
        BinOp::LShl => BinOp::IShl,
        _ => return None,
    })
}

/// Whether `(int)` of this long expression is cheaper in int arithmetic (`emit_long_as_int`):
/// an int widened to long, a constant, or a low-bits operator with such an operand. A left
/// shift counts only by a constant below 32, for which `(int)(a << n)` is `(int)a << n`.
fn long_narrows(e: &IrExpr) -> bool {
    match e {
        IrExpr::UnOp { op: UnOp::I2L, .. } | IrExpr::LongConst(_) => true,
        IrExpr::BinOp {
            op: BinOp::LShl,
            lhs,
            rhs,
            ..
        } => matches!(rhs.as_ref(), IrExpr::IntConst(n) if (n & 63) < 32) && long_narrows(lhs),
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            int_op_of_long(*op).is_some() && (long_narrows(lhs) || long_narrows(rhs))
        }
        _ => false,
    }
}

fn format_int_mask(v: i32) -> String {
    if (0..=9).contains(&v) || v == -1 {
        return v.to_string();
    }
    let bits = v as u32;
    if v > 0 || bits.count_ones() <= 16 {
        return format!("0x{bits:x}");
    }
    let c = !bits;
    if c & c.wrapping_add(1) == 0 {
        format!("~0x{c:x}")
    } else {
        format!("0x{bits:x}")
    }
}

/// A `long` used as a bit mask, as `format_int_mask` (BigInt literals; a negative that is not the
/// complement of a low mask stays decimal).
fn format_long_mask(v: i64) -> String {
    if (0..=9).contains(&v) || v == -1 {
        return format!("{v}n");
    }
    if v > 0 {
        return format!("0x{v:x}n");
    }
    let c = !(v as u64);
    if c & c.wrapping_add(1) == 0 {
        format!("~0x{c:x}n")
    } else {
        format!("{v}n")
    }
}

fn wrap_operand(s: &str) -> String {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return "()".to_string();
    }
    // `~x` of an operand that needs no parentheses itself (`~0x7f`, `~flags`)
    if let Some(rest) = trimmed.strip_prefix('~')
        && !rest.is_empty()
        && wrap_operand(rest) == rest
    {
        return trimmed.to_string();
    }
    // Already balanced outer parens
    if trimmed.starts_with('(') && trimmed.ends_with(')') && has_matching_outer_parens(trimmed) {
        return trimmed.to_string();
    }
    // Simple identifier, field chain (`this.field_12`), or non-negative number/bigint literal
    if trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b == b'.')
    {
        return trimmed.to_string();
    }
    // Direct call / member / non-null postfix expression (`arrayAtI8(...)`, `this.field!.length`)
    if is_atomic_postfix_expr(trimmed) {
        return trimmed.to_string();
    }
    format!("({trimmed})")
}

fn invalidate_non_null_in_ir(st: &IrStmt, nn: &mut NonNullState) {
    match st {
        IrStmt::AssignLocal { dst, .. } => {
            nn.locals.remove(dst);
            nn.null_locals.remove(dst);
            nn.narrowed_int_locals.remove(dst);
            nn.narrowed_array_lengths.remove(dst);
        }
        IrStmt::AssignTemp { id, .. } => {
            nn.temps.remove(id);
        }
        IrStmt::AssignStackReg { reg, .. } => {
            nn.stacks.remove(reg);
        }
        IrStmt::PutField {
            receiver, field, ..
        } => {
            if matches!(receiver, IrExpr::This(_)) {
                nn.this_fields.remove(&field.name);
                nn.this_nested_fields.retain(|(f1, _)| f1 != &field.name);
            } else {
                nn.this_nested_fields.retain(|(_, f2)| f2 != &field.name);
            }
        }
        IrStmt::PutStatic { field, .. } => {
            nn.static_fields
                .remove(&(field.owner.clone(), field.name.clone()));
        }
        _ => {}
    }
}

fn invalidate_non_null_in_stmts(stmts: &[StructuredStmt], nn: &mut NonNullState) {
    for s in stmts {
        match s {
            StructuredStmt::Ir(ir_st) => invalidate_non_null_in_ir(ir_st, nn),
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                invalidate_non_null_in_stmts(then_body, nn);
                invalidate_non_null_in_stmts(else_body, nn);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => invalidate_non_null_in_stmts(body, nn),
            StructuredStmt::Labeled { body, .. } => {
                invalidate_non_null_in_stmts(std::slice::from_ref(body.as_ref()), nn)
            }
            StructuredStmt::For {
                init, step, body, ..
            } => {
                if let Some(st) = init {
                    invalidate_non_null_in_ir(st, nn);
                }
                if let Some(st) = step {
                    invalidate_non_null_in_ir(st, nn);
                }
                invalidate_non_null_in_stmts(body, nn);
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    invalidate_non_null_in_stmts(b, nn);
                }
                invalidate_non_null_in_stmts(default, nn);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                invalidate_non_null_in_stmts(try_body, nn);
                for c in catches {
                    invalidate_non_null_in_stmts(&c.body, nn);
                }
            }
            StructuredStmt::Dispatch { .. } => nn.clear(),
            _ => {}
        }
    }
}

fn has_matching_outer_parens(s: &str) -> bool {
    let mut depth = 0i32;
    for (idx, ch) in s.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 && idx + 1 < s.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn wrap_concat_part(expr: &IrExpr, rendered: String) -> String {
    match expr {
        IrExpr::BinOp { .. } => format!("({rendered})"),
        _ => rendered,
    }
}

fn strip_outer_parens(s: &str) -> &str {
    let mut cur = s.trim();
    while cur.starts_with('(') && cur.ends_with(')') && has_matching_outer_parens(cur) {
        cur = &cur[1..cur.len() - 1];
    }
    cur
}

fn collect_used_stack_regs(stmts: &[StructuredStmt]) -> BTreeSet<StackReg> {
    let mut out = BTreeSet::new();
    collect_sr_stmts(stmts, &mut out);
    out
}

/// Whether `target` is assigned anywhere in `stmts`.
fn assigns_stack_reg_in_stmts(stmts: &[StructuredStmt], target: StackReg) -> bool {
    fn ir(s: &IrStmt, target: StackReg) -> bool {
        matches!(s, IrStmt::AssignStackReg { reg, .. } if *reg == target)
    }
    stmts.iter().any(|st| match st {
        StructuredStmt::Ir(s) => ir(s, target),
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => {
            assigns_stack_reg_in_stmts(then_body, target)
                || assigns_stack_reg_in_stmts(else_body, target)
        }
        StructuredStmt::While { body, .. }
        | StructuredStmt::DoWhile { body, .. }
        | StructuredStmt::Loop { body }
        | StructuredStmt::Block(body) => assigns_stack_reg_in_stmts(body, target),
        StructuredStmt::For {
            init, step, body, ..
        } => {
            init.as_deref().is_some_and(|s| ir(s, target))
                || step.as_deref().is_some_and(|s| ir(s, target))
                || assigns_stack_reg_in_stmts(body, target)
        }
        StructuredStmt::Labeled { body, .. } => {
            assigns_stack_reg_in_stmts(std::slice::from_ref(body.as_ref()), target)
        }
        StructuredStmt::Switch { cases, default, .. } => {
            cases
                .iter()
                .any(|(_, b)| assigns_stack_reg_in_stmts(b, target))
                || assigns_stack_reg_in_stmts(default, target)
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            assigns_stack_reg_in_stmts(try_body, target)
                || catches
                    .iter()
                    .any(|c| assigns_stack_reg_in_stmts(&c.body, target))
        }
        // A dispatcher keeps its registers.
        StructuredStmt::Dispatch { .. } => true,
        _ => false,
    })
}

/// Whether `target` is read in `stmts` outside every catch body (catch bodies get the exception
/// in it fresh; anywhere else it carries a value across statements).
fn stack_reg_read_outside_catches(stmts: &[StructuredStmt], target: StackReg) -> bool {
    stmts.iter().any(|st| match st {
        StructuredStmt::TryCatch { try_body, .. } => {
            stack_reg_read_outside_catches(try_body, target)
        }
        StructuredStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            let mut set = BTreeSet::new();
            collect_sr_cond(cond, &mut set);
            set.contains(&target)
                || stack_reg_read_outside_catches(then_body, target)
                || stack_reg_read_outside_catches(else_body, target)
        }
        StructuredStmt::While { cond, body } | StructuredStmt::DoWhile { body, cond } => {
            let mut set = BTreeSet::new();
            collect_sr_cond(cond, &mut set);
            set.contains(&target) || stack_reg_read_outside_catches(body, target)
        }
        StructuredStmt::For {
            init,
            cond,
            step,
            body,
        } => {
            let mut set = BTreeSet::new();
            collect_sr_cond(cond, &mut set);
            for s in init.iter().chain(step) {
                collect_sr_ir_stmt(s, &mut set);
            }
            set.contains(&target) || stack_reg_read_outside_catches(body, target)
        }
        StructuredStmt::Loop { body } | StructuredStmt::Block(body) => {
            stack_reg_read_outside_catches(body, target)
        }
        StructuredStmt::Labeled { body, .. } => {
            stack_reg_read_outside_catches(std::slice::from_ref(body.as_ref()), target)
        }
        StructuredStmt::Switch { cases, default, .. } => {
            uses_stack_reg_in_stmts(std::slice::from_ref(st), target)
                && (cases
                    .iter()
                    .any(|(_, b)| stack_reg_read_outside_catches(b, target))
                    || stack_reg_read_outside_catches(default, target)
                    || {
                        let StructuredStmt::Switch { expr, .. } = st else {
                            unreachable!()
                        };
                        let mut set = BTreeSet::new();
                        collect_sr_expr(expr, &mut set);
                        set.contains(&target)
                    })
        }
        StructuredStmt::Dispatch { .. } => true,
        other => uses_stack_reg_in_stmts(std::slice::from_ref(other), target),
    })
}

/// Names a synthetic variable must not take: runtime helpers and globals the emitted code calls
/// unqualified (a local of the same name would shadow them).
const SYNTHETIC_NAME_DENYLIST: &[&str] = &[
    "Promise",
    "BigInt",
    "Number",
    "String",
    "Math",
    "Error",
    "Array",
    "Object",
    "undefined",
    "null",
    "globalThis",
    "window",
    "document",
    "console",
];

/// `base`, or `base2`, `base3`, ... -- the first not in `taken` (nor a reserved word).
fn unique_name(base: &str, taken: &HashSet<String>) -> String {
    let ok = |n: &str| !taken.contains(n) && !lazarus_hierarchy::is_js_ts_reserved(n);
    if ok(base) {
        return base.to_string();
    }
    (2..).map(|i| format!("{base}{i}")).find(|n| ok(n)).unwrap()
}

/// The end of a `$tN` / `$sN_x` token starting at `i` (or `i` if there is none).
fn synthetic_token_end(bytes: &[u8], i: usize) -> usize {
    let mut j = i + 2;
    if bytes.get(i + 1) == Some(&b't') {
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j == i + 2 || (j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_'))
        {
            return i;
        }
        return j;
    }
    // `$sN_x`
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j == i + 2 || bytes.get(j) != Some(&b'_') || j + 1 >= bytes.len() {
        return i;
    }
    let k = j + 2;
    if !matches!(bytes[j + 1], b'i' | b'j' | b'f' | b'd' | b'r')
        || (k < bytes.len() && (bytes[k].is_ascii_alphanumeric() || bytes[k] == b'_'))
    {
        return i;
    }
    k
}

fn rename_synthetic_tokens(text: &str, names: &HashMap<String, String>) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut last = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'$' && (bytes[i + 1] == b't' || bytes[i + 1] == b's') {
            let prev_ok = i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let end = synthetic_token_end(bytes, i);
            if prev_ok
                && end > i
                && let Some(name) = names.get(&text[i..end])
            {
                out.push_str(&text[last..i]);
                out.push_str(name);
                last = end;
                i = end;
                continue;
            }
        }
        i += 1;
    }
    out.push_str(&text[last..]);
    out
}

/// Values assigned to temps (`$tN`) and stack registers (`$sN_x`), in traversal order.
fn collect_first_assignments(stmts: &[StructuredStmt], out: &mut Vec<(String, IrExpr)>) {
    fn ir(s: &IrStmt, out: &mut Vec<(String, IrExpr)>) {
        match s {
            IrStmt::AssignTemp { id, value, .. } => out.push((format!("$t{id}"), value.clone())),
            IrStmt::AssignStackReg { reg, value, .. } => {
                out.push((stack_reg_name(*reg), value.clone()))
            }
            _ => {}
        }
    }
    for st in stmts {
        match st {
            StructuredStmt::Ir(s) => ir(s, out),
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                collect_first_assignments(then_body, out);
                collect_first_assignments(else_body, out);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => collect_first_assignments(body, out),
            StructuredStmt::For {
                init, step, body, ..
            } => {
                if let Some(s) = init {
                    ir(s, out);
                }
                collect_first_assignments(body, out);
                if let Some(s) = step {
                    ir(s, out);
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                collect_first_assignments(std::slice::from_ref(body.as_ref()), out)
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    collect_first_assignments(b, out);
                }
                collect_first_assignments(default, out);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                collect_first_assignments(try_body, out);
                for c in catches {
                    collect_first_assignments(&c.body, out);
                }
            }
            StructuredStmt::Dispatch { cases, .. } => {
                for c in cases {
                    for s in &c.stmts {
                        ir(s, out);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Removes `let $sN_x: ...;` declarations written at `from` that nothing after them uses.
fn drop_unused_stack_decls(out: &mut String, from: usize) {
    let tail = out[from..].to_string();
    let mut kept = String::with_capacity(tail.len());
    for line in tail.split_inclusive('\n') {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("let $s")
            && let Some(end) = rest.find(':')
        {
            let name = format!("$s{}", &rest[..end]);
            let uses = tail.matches(name.as_str()).count();
            if uses <= 1 {
                continue;
            }
        }
        kept.push_str(line);
    }
    out.truncate(from);
    out.push_str(&kept);
}

fn uses_stack_reg_in_stmts(stmts: &[StructuredStmt], target: StackReg) -> bool {
    collect_used_stack_regs(stmts).contains(&target)
}

fn stmts_always_exit(stmts: &[StructuredStmt]) -> bool {
    let Some(last) = stmts.last() else {
        return false;
    };
    match last {
        StructuredStmt::Return(_)
        | StructuredStmt::ReturnBool(_)
        | StructuredStmt::Throw(_)
        | StructuredStmt::Break
        | StructuredStmt::BreakLabel(_)
        | StructuredStmt::Continue
        | StructuredStmt::ContinueLabel(_) => true,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => stmts_always_exit(then_body) && stmts_always_exit(else_body),
        StructuredStmt::TryCatch {
            try_body, catches, ..
        } => stmts_always_exit(try_body) && catches.iter().all(|c| stmts_always_exit(&c.body)),
        _ => false,
    }
}

fn collect_sr_stmts(stmts: &[StructuredStmt], out: &mut BTreeSet<StackReg>) {
    for st in stmts {
        match st {
            StructuredStmt::Ir(s) => collect_sr_ir_stmt(s, out),
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                collect_sr_cond(cond, out);
                collect_sr_stmts(then_body, out);
                collect_sr_stmts(else_body, out);
            }
            StructuredStmt::While { cond, body } | StructuredStmt::DoWhile { body, cond } => {
                collect_sr_cond(cond, out);
                collect_sr_stmts(body, out);
            }
            StructuredStmt::For {
                init,
                cond,
                step,
                body,
            } => {
                if let Some(s) = init {
                    collect_sr_ir_stmt(s, out);
                }
                collect_sr_cond(cond, out);
                if let Some(s) = step {
                    collect_sr_ir_stmt(s, out);
                }
                collect_sr_stmts(body, out);
            }
            StructuredStmt::Loop { body } | StructuredStmt::Block(body) => {
                collect_sr_stmts(body, out)
            }
            StructuredStmt::Labeled { body, .. } => {
                collect_sr_stmts(std::slice::from_ref(body.as_ref()), out)
            }
            StructuredStmt::Switch {
                expr,
                cases,
                default,
            } => {
                collect_sr_expr(expr, out);
                for (_, b) in cases {
                    collect_sr_stmts(b, out);
                }
                collect_sr_stmts(default, out);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                collect_sr_stmts(try_body, out);
                for c in catches {
                    let ex_reg = StackReg {
                        slot: 0,
                        bucket: TypeBucket::Ref,
                    };
                    let body = strip_discarded_ex_stmt(&c.body, ex_reg);
                    let body = extract_direct_catch_local(body, ex_reg)
                        .map(|(_, rest)| rest)
                        .unwrap_or(body);
                    collect_sr_stmts(body, out);
                }
            }
            StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => collect_sr_expr(e, out),
            StructuredStmt::ReturnBool(c) => collect_sr_cond(c, out),
            StructuredStmt::Dispatch { cases, .. } => {
                for c in cases {
                    if !c.exception_edges.is_empty() || c.is_handler_entry {
                        out.insert(StackReg {
                            slot: 0,
                            bucket: TypeBucket::Ref,
                        });
                    }
                    for s in &c.stmts {
                        collect_sr_ir_stmt(s, out);
                    }
                    match &c.terminator {
                        IrTerminator::CondBranch { cond, .. } => collect_sr_cond(cond, out),
                        IrTerminator::Switch { expr, .. }
                        | IrTerminator::Return(Some(expr))
                        | IrTerminator::Throw(expr) => collect_sr_expr(expr, out),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_sr_ir_stmt(s: &IrStmt, out: &mut BTreeSet<StackReg>) {
    match s {
        IrStmt::Expr(IrExpr::StackReg(_, _)) => {}
        IrStmt::AssignStackReg { reg, value, .. } => {
            out.insert(*reg);
            collect_sr_expr(value, out);
        }
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_sr_expr(value, out),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_sr_expr(array, out);
            collect_sr_expr(index, out);
            collect_sr_expr(value, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_sr_expr(receiver, out);
            collect_sr_expr(value, out);
        }
    }
}

fn collect_sr_cond(cond: &IrCondition, out: &mut BTreeSet<StackReg>) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_sr_expr(lhs, out);
            collect_sr_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_sr_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_sr_cond(a, out);
            collect_sr_cond(b, out);
        }
    }
}

fn collect_sr_expr(e: &IrExpr, out: &mut BTreeSet<StackReg>) {
    match e {
        IrExpr::StackReg(r, _) => {
            out.insert(*r);
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_sr_expr(lhs, out);
            collect_sr_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => collect_sr_expr(operand, out),
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_sr_expr(array, out);
            collect_sr_expr(index, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_sr_expr(r, out);
            }
            for a in args {
                collect_sr_expr(a, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_sr_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_sr_cond(cond, out);
            collect_sr_expr(then_expr, out);
            collect_sr_expr(else_expr, out);
        }
        _ => {}
    }
}

fn quote_ts_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\'' => out.push_str("\\'"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0' => {
                // In strict mode (ES modules), `\0` followed by any ASCII digit is a forbidden
                // legacy octal escape (TS1487).
                if chars.peek().is_some_and(|c| c.is_ascii_digit()) {
                    out.push_str("\\u0000");
                } else {
                    out.push_str("\\0");
                }
            }
            // A lone surrogate kept by the class-file reader goes back out as its own code unit.
            c if let Some(unit) = lazarus_classfile::mutf8::lone_surrogate_of(c) => {
                let _ = write!(out, "\\u{unit:04x}");
            }
            c if (c as u32) < 0x20
                || (0x7f..=0x9f).contains(&(c as u32))
                || c == '\u{2028}'
                || c == '\u{2029}' =>
            {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('\'');
    out
}

/// `C < x` or `a.length > i`: a constant on the left, or a plain local on the right of something
/// that is neither, where moving the right side first changes nothing it reads.
fn comparison_reads_backwards(lhs: &IrExpr, rhs: &IrExpr) -> bool {
    let is_const = |e: &IrExpr| matches!(e, IrExpr::IntConst(_) | IrExpr::LongConst(_));
    if is_const(lhs) {
        return !is_const(rhs);
    }
    let IrExpr::Local(lv, _) = rhs else {
        return false;
    };
    if matches!(lhs, IrExpr::Local(..)) {
        return false;
    }
    let mut writes_it = false;
    let mut scan = |e: &IrExpr| {
        if matches!(e, IrExpr::PostIncLocal { var, .. } if var == lv) {
            writes_it = true;
        }
    };
    lazarus_ir::temps::visit_exprs_pub(lhs, &mut scan);
    !writes_it
}

fn negate_bool_ts(expr: &str) -> String {
    if let Some(inner) = expr.strip_prefix('!')
        && (is_atomic_postfix_expr(inner) || (!inner.starts_with('(') && !inner.contains(' ')))
    {
        return inner.to_string();
    }
    // A call or member chain needs no parentheses: `!a.b(c, d)`.
    if expr.contains(' ') && !is_atomic_postfix_expr(expr) {
        format!("!({expr})")
    } else {
        format!("!{expr}")
    }
}

fn is_bool_compatible_expr(
    expr: &IrExpr,
    target: LocalVar,
    native_bools: &HashSet<LocalVar>,
) -> bool {
    match expr {
        IrExpr::IntConst(0 | 1) => true,
        IrExpr::Local(lv, _) => *lv == target || native_bools.contains(lv),
        IrExpr::GetField { field, .. } | IrExpr::GetStatic { field, .. } => field.descriptor == "Z",
        IrExpr::Invoke { method, .. } => method.descriptor.ends_with(")Z"),
        IrExpr::InstanceOf { .. } => true,
        IrExpr::Ternary {
            then_expr,
            else_expr,
            ..
        } => {
            is_bool_compatible_expr(then_expr, target, native_bools)
                && is_bool_compatible_expr(else_expr, target, native_bools)
        }
        IrExpr::BinOp {
            op: BinOp::IXor,
            lhs,
            rhs,
            ..
        } => {
            (matches!(rhs.as_ref(), IrExpr::IntConst(1))
                && is_bool_compatible_expr(lhs, target, native_bools))
                || (matches!(lhs.as_ref(), IrExpr::IntConst(1))
                    && is_bool_compatible_expr(rhs, target, native_bools))
        }
        _ => false,
    }
}

fn all_writes_bool_compatible(
    stmts: &[StructuredStmt],
    target: LocalVar,
    native_bools: &HashSet<LocalVar>,
) -> bool {
    fn check_ir(st: &IrStmt, target: LocalVar, native_bools: &HashSet<LocalVar>) -> bool {
        match st {
            IrStmt::AssignLocal { dst, value } if *dst == target => {
                is_bool_compatible_expr(value, target, native_bools)
            }
            _ => true,
        }
    }
    for s in stmts {
        let ok = match s {
            StructuredStmt::Ir(st) => check_ir(st, target, native_bools),
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                all_writes_bool_compatible(then_body, target, native_bools)
                    && all_writes_bool_compatible(else_body, target, native_bools)
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => all_writes_bool_compatible(body, target, native_bools),
            StructuredStmt::For {
                init, step, body, ..
            } => {
                init.as_deref()
                    .is_none_or(|st| check_ir(st, target, native_bools))
                    && step
                        .as_deref()
                        .is_none_or(|st| check_ir(st, target, native_bools))
                    && all_writes_bool_compatible(body, target, native_bools)
            }
            StructuredStmt::Switch { cases, default, .. } => {
                cases
                    .iter()
                    .all(|(_, body)| all_writes_bool_compatible(body, target, native_bools))
                    && all_writes_bool_compatible(default, target, native_bools)
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                all_writes_bool_compatible(try_body, target, native_bools)
                    && catches
                        .iter()
                        .all(|c| all_writes_bool_compatible(&c.body, target, native_bools))
            }
            StructuredStmt::Labeled { body, .. } => all_writes_bool_compatible(
                std::slice::from_ref(body.as_ref()),
                target,
                native_bools,
            ),
            StructuredStmt::Dispatch { cases, .. } => cases
                .iter()
                .all(|c| c.stmts.iter().all(|st| check_ir(st, target, native_bools))),
            StructuredStmt::Break
            | StructuredStmt::BreakLabel(_)
            | StructuredStmt::Continue
            | StructuredStmt::ContinueLabel(_)
            | StructuredStmt::Return(_)
            | StructuredStmt::ReturnBool(_)
            | StructuredStmt::Throw(_) => true,
        };
        if !ok {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod step_tests {
    use super::*;

    fn i() -> IrExpr {
        IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        )
    }

    fn step(op: BinOp, by: i32) -> IrStmt {
        IrStmt::AssignLocal {
            dst: LocalVar {
                slot: 1,
                bucket: TypeBucket::Int,
            },
            value: IrExpr::BinOp {
                op,
                lhs: Box::new(i()),
                rhs: Box::new(IrExpr::IntConst(by)),
                ty: IrType::Int,
            },
        }
    }

    fn test(op: CmpOp, lhs: IrExpr, rhs: IrExpr) -> IrCondition {
        IrCondition::IntCmp { op, lhs, rhs }
    }

    fn by(cond: IrCondition, st: IrStmt) -> Option<i32> {
        counting_step(&cond, &st).map(|(_, by)| by)
    }

    #[test]
    fn a_step_toward_the_bound_of_its_test_needs_no_wrap() {
        let n = || {
            IrExpr::Local(
                LocalVar {
                    slot: 2,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            )
        };
        let k = IrExpr::IntConst;
        assert_eq!(
            by(test(CmpOp::Le, i(), k(384)), step(BinOp::IAdd, 32)),
            Some(32)
        );
        assert_eq!(
            by(test(CmpOp::Gt, i(), k(0)), step(BinOp::ISub, 3)),
            Some(-3)
        );
        assert_eq!(by(test(CmpOp::Gt, n(), i()), step(BinOp::IAdd, 8)), Some(8));
        // moving away from the bound, or with no bound, the counter can wrap
        assert_eq!(by(test(CmpOp::Ge, i(), k(0)), step(BinOp::IAdd, 32)), None);
        assert_eq!(by(test(CmpOp::Ne, i(), n()), step(BinOp::IAdd, 32)), None);
        // a constant bound must leave room for the last step
        assert_eq!(
            by(
                test(CmpOp::Lt, i(), k(i32::MAX - 31)),
                step(BinOp::IAdd, 32)
            ),
            Some(32)
        );
        assert_eq!(
            by(
                test(CmpOp::Le, i(), k(i32::MAX - 31)),
                step(BinOp::IAdd, 32)
            ),
            None
        );
    }
}

#[cfg(test)]
mod tail_return_tests {
    use super::*;

    fn work(slot: u16) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::AssignLocal {
            dst: LocalVar {
                slot,
                bucket: TypeBucket::Int,
            },
            value: IrExpr::IntConst(1),
        })
    }

    fn attempt(
        try_body: Vec<StructuredStmt>,
        catch_type: Option<&str>,
        handler: Vec<StructuredStmt>,
    ) -> StructuredStmt {
        StructuredStmt::TryCatch {
            try_body,
            catches: vec![StructuredCatch {
                catch_type: catch_type.map(str::to_string),
                body: handler,
            }],
        }
    }

    /// The statement paths (`t` try body, `c` catch, `i`/`e` if arms, numbers for positions)
    /// of the returns left unwritten.
    fn unwritten(stmts: &[StructuredStmt]) -> Vec<String> {
        let mut set = HashSet::new();
        returns_at_the_end(stmts, &mut set);
        let mut found = Vec::new();
        fn walk(
            stmts: &[StructuredStmt],
            path: &str,
            set: &HashSet<*const StructuredStmt>,
            found: &mut Vec<String>,
        ) {
            for (i, s) in stmts.iter().enumerate() {
                let here = format!("{path}{i}");
                if set.contains(&(s as *const _)) {
                    found.push(here.clone());
                }
                match s {
                    StructuredStmt::TryCatch { try_body, catches } => {
                        walk(try_body, &format!("{here}t"), set, found);
                        for c in catches {
                            walk(&c.body, &format!("{here}c"), set, found);
                        }
                    }
                    StructuredStmt::If {
                        then_body,
                        else_body,
                        ..
                    } => {
                        walk(then_body, &format!("{here}i"), set, found);
                        walk(else_body, &format!("{here}e"), set, found);
                    }
                    _ => {}
                }
            }
        }
        walk(stmts, "", &set, &mut found);
        found
    }

    #[test]
    fn a_return_that_only_reaches_the_end_of_the_method_goes_unwritten() {
        let ret = || StructuredStmt::Return(None);
        // try { a; return; } catch { b; return; } return;  (the last is the emitter's own)
        assert_eq!(
            unwritten(&[
                attempt(vec![work(1), ret()], None, vec![work(2), ret()]),
                ret()
            ]),
            ["0t1", "0c1"]
        );
        // a catch that only returns does nothing
        assert_eq!(
            unwritten(&[attempt(vec![work(1)], None, vec![ret()])]),
            ["0c0"]
        );
        // something after the `try`: its returns skip it
        assert!(
            unwritten(&[
                attempt(vec![work(1), ret()], None, vec![work(2), ret()]),
                work(3)
            ])
            .is_empty()
        );
        // a `finally` that returns drops the exception in flight
        assert_eq!(
            unwritten(&[attempt(
                vec![work(1), ret()],
                Some(lazarus_cfg::FINALLY_CATCH),
                vec![work(2), ret()]
            )]),
            ["0t1"]
        );
        // `if (c) { return; } else { b; return; }`: an arm holding only `return;` keeps it
        let cond = IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: IrExpr::IntConst(0),
            rhs: IrExpr::IntConst(0),
        };
        assert_eq!(
            unwritten(&[StructuredStmt::If {
                cond,
                then_body: vec![ret()],
                else_body: vec![work(2), ret()],
            }]),
            ["0e1"]
        );
    }
}
