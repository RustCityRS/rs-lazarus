pub mod cfg_check;
pub mod scc;

use std::collections::{BTreeMap, BTreeSet};

use lazarus_classfile::{
    ClassFile, Instruction, LoadedArchive, class_name_from_type_entry, parse_field_descriptor,
    parse_method_descriptor,
};
use serde::{Deserialize, Serialize};

const JS_TS_RESERVED: &[&str] = &[
    "abstract",
    "arguments",
    "as",
    "async",
    "await",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "constructor",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "double",
    "else",
    "enum",
    "eval",
    "export",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "function",
    "goto",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "int",
    "interface",
    "let",
    "long",
    "native",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "volatile",
    "while",
    "with",
    "yield",
];

pub fn is_js_ts_reserved(name: &str) -> bool {
    JS_TS_RESERVED.binary_search(&name).is_ok()
}

/// Known blocking JVM stdlib methods that seed async call-graph coloring.
pub fn is_blocking_jdk_call(owner: &str, name: &str, _desc: &str) -> bool {
    matches!(
        (owner, name),
        ("java/lang/Thread", "sleep" | "join")
            | ("java/lang/Object", "wait")
            | (
                "java/io/InputStream" | "java/io/FilterInputStream" | "java/io/BufferedInputStream",
                "read"
            )
            // (`RandomAccessFile` reads are synchronous in the runtime: a disk worker's OPFS files,
            // reached through shared memory, or every file held in memory.)
            | (
                "java/io/DataInputStream",
                "read"
                    | "readFully"
                    | "readByte"
                    | "readUnsignedByte"
                    | "readShort"
                    | "readUnsignedShort"
                    | "readInt"
                    | "readLong"
                    | "readUTF"
                    | "readLine"
            )
            // (A method called reflectively may be `async`, e.g. 647's D3D toolkit constructor
            // `cka.createToolkit` behind `naa.a`; its caller must await what `invoke` returns.)
            | ("java/lang/reflect/Method", "invoke")
            | ("java/net/Socket", "<init>" | "connect")
            | ("java/net/URL", "openStream")
            | ("java/net/URLConnection", "getInputStream" | "getContentLength" | "connect")
            | ("java/io/FileDescriptor", "sync")
            | ("java/net/HttpURLConnection" | "javax/net/ssl/HttpsURLConnection",
                "connect" | "getResponseCode" | "getResponseMessage" | "getHeaderFields" | "getInputStream")
            | ("java/util/concurrent/Future", "get")
            | ("java/util/concurrent/locks/ReentrantLock", "lock")
            | ("java/security/cert/CertificateFactory", "generateCertificate")
            // (A client's `FileFilter.accept` may suspend, and the dialog waits for it.)
            | ("javax/swing/JFileChooser", "showOpenDialog")
            | ("java/awt/MediaTracker", "waitForAll" | "waitForID") // Not `javax/imageio/ImageIO.read`: std decodes PNG and JPEG synchronously. Awaiting it made
                                                                    // every 742 texture, sprite, font and model draw async.
    )
}

/// Void-returning crash/telemetry methods that may be `async` internally without
/// forcing every caller (e.g. `catch` blocks across the entire client) to become `async`.
pub fn is_fire_and_forget_method(owner: &str, name: &str, desc: &str) -> bool {
    matches!(
        (owner, name, desc),
        ("sign/signlink", "reporterror", "(Ljava/lang/String;)V")
            // OSRS 235 ClientError.reportClientError sends diagnostics after logging locally.
            | ("pq", "av", "(Ljava/lang/String;Ljava/lang/Throwable;I)V")
    )
}

/// Computes the exact fixed-point set of internal `(class, method, descriptor)` tuples
/// that must be emitted as `async` in TypeScript because they transitively invoke a
/// blocking JVM/browser API or share a virtual override hierarchy with an `async` method.
pub fn compute_async_methods(classes: &[ClassFile]) -> BTreeSet<(String, String, String)> {
    type MethodKey = (String, String, String);

    let internal_classes: BTreeSet<&str> = classes.iter().map(|c| c.this_class.as_str()).collect();
    let mut reverse_calls: BTreeMap<MethodKey, BTreeSet<MethodKey>> = BTreeMap::new();
    let mut async_seeds: BTreeSet<MethodKey> = BTreeSet::new();

    // Bidirectional hierarchy links for virtual override consistency
    let mut parents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut defined_virtual: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();

    for cf in classes {
        if let Some(sup) = &cf.super_class
            && internal_classes.contains(sup.as_str())
        {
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

    for cf in classes {
        for m in &cf.methods {
            let Some(code) = &m.code else {
                continue;
            };
            let caller_key: MethodKey =
                (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
            for ins in &code.instructions {
                let idx = match &ins.op {
                    Instruction::InvokeVirtual(i)
                    | Instruction::InvokeSpecial(i)
                    | Instruction::InvokeStatic(i)
                    | Instruction::InvokeInterface { index: i, .. } => *i,
                    _ => continue,
                };
                let Ok(mref) = cf.constant_pool.method_ref(idx) else {
                    continue;
                };
                let Some(owner) = class_name_from_type_entry(&mref.owner) else {
                    continue;
                };

                if !internal_classes.contains(owner) {
                    if is_blocking_jdk_call(owner, &mref.name, &mref.descriptor) {
                        async_seeds.insert(caller_key.clone());
                    }
                } else if !is_fire_and_forget_method(owner, &mref.name, &mref.descriptor) {
                    // Resolve the declaring class in internal hierarchy if inherited
                    let mut target_owner = owner.to_string();
                    if let Some(mset) = defined_virtual.get(owner)
                        && !mset.contains(&(mref.name.clone(), mref.descriptor.clone()))
                    {
                        let mut cur = owner.to_string();
                        while let Some(ps) = parents.get(&cur) {
                            let Some(next) = ps.first() else { break };
                            cur = next.clone();
                            if defined_virtual.get(&cur).is_some_and(|s| {
                                s.contains(&(mref.name.clone(), mref.descriptor.clone()))
                            }) {
                                target_owner = cur;
                                break;
                            }
                        }
                    }
                    let callee_key = (target_owner, mref.name.clone(), mref.descriptor.clone());
                    reverse_calls
                        .entry(callee_key)
                        .or_default()
                        .insert(caller_key.clone());
                }
            }
        }
    }

    let mut async_set: BTreeSet<MethodKey> = async_seeds.clone();
    let mut worklist: Vec<MethodKey> = async_seeds.into_iter().collect();

    while let Some(key) = worklist.pop() {
        // Never propagate through fire-and-forget barriers
        if !is_fire_and_forget_method(&key.0, &key.1, &key.2)
            && let Some(callers) = reverse_calls.get(&key)
        {
            for caller in callers {
                if caller.1 != "<clinit>" && async_set.insert(caller.clone()) {
                    worklist.push(caller.clone());
                }
            }
        }

        // Propagate BOTH down to subclasses and up to superclasses/interfaces for virtual overrides
        if key.1 != "<init>" && key.1 != "<clinit>" {
            let sig = (key.1.clone(), key.2.clone());
            // Downward
            let mut down = vec![key.0.as_str()];
            while let Some(cur) = down.pop() {
                if let Some(ch) = children.get(cur) {
                    for c in ch {
                        down.push(c.as_str());
                        if defined_virtual.get(c).is_some_and(|s| s.contains(&sig)) {
                            let k = (c.clone(), sig.0.clone(), sig.1.clone());
                            if async_set.insert(k.clone()) {
                                worklist.push(k);
                            }
                        }
                    }
                }
            }
            // Upward
            let mut up = vec![key.0.as_str()];
            while let Some(cur) = up.pop() {
                if let Some(ps) = parents.get(cur) {
                    for p in ps {
                        up.push(p.as_str());
                        if defined_virtual.get(p).is_some_and(|s| s.contains(&sig)) {
                            let k = (p.clone(), sig.0.clone(), sig.1.clone());
                            if async_set.insert(k.clone()) {
                                worklist.push(k);
                            }
                        }
                    }
                }
            }
        }
    }

    async_set
}

pub fn is_native_engine_package(class_name: &str) -> bool {
    class_name.starts_with("jaggl/")
        || class_name.starts_with("jagdx/")
        || class_name.starts_with("jaclib/")
        || class_name.starts_with("jagtheora/")
        || class_name.starts_with("javax/media/opengl/")
        || class_name.starts_with("com/ms/")
        || class_name.starts_with("com/sun/")
}

pub fn categorize_external_class(class_name: &str) -> &'static str {
    if class_name.starts_with("java/lang/") {
        "java.lang"
    } else if class_name.starts_with("java/io/") {
        "java.io"
    } else if class_name.starts_with("java/net/") {
        "java.net"
    } else if class_name.starts_with("java/nio/") {
        "java.nio"
    } else if class_name.starts_with("java/util/") {
        "java.util"
    } else if class_name.starts_with("java/math/") {
        "java.math"
    } else if class_name.starts_with("java/security/") {
        "java.security"
    } else if class_name.starts_with("java/applet/") {
        "java.applet"
    } else if class_name.starts_with("java/awt/") {
        "java.awt"
    } else if class_name.starts_with("javax/sound/") {
        "javax.sound"
    } else if class_name.starts_with("javax/swing/") {
        "javax.swing"
    } else if class_name.starts_with("javax/media/") {
        "javax.media"
    } else if class_name.starts_with("javax/") {
        "javax.other"
    } else if class_name.starts_with("sun/") {
        "sun.*"
    } else if class_name.starts_with("netscape/") {
        "netscape.*"
    } else if class_name.starts_with("com/ms/") {
        "com.ms.*"
    } else if class_name.starts_with("com/sun/") {
        "com.sun.*"
    } else if is_native_engine_package(class_name) {
        "rs2.native_engine"
    } else {
        "other"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditReport {
    pub archive_path: String,
    pub total_classes: usize,
    pub interfaces: usize,
    pub abstract_classes: usize,
    pub total_fields: usize,
    pub total_methods: usize,
    pub native_methods: usize,
    pub total_instructions: usize,
    pub class_versions: BTreeMap<String, usize>,
    pub jsr_ret_methods: usize,
    pub jsr_ret_instructions: usize,
    pub invokedynamic_instructions: usize,
    pub monitor_instructions: usize,
    pub exception_handlers: usize,
    pub irreducible_cfgs_normal: usize,
    pub irreducible_cfgs_with_ex: usize,
    pub reserved_keyword_names: usize,
    pub clinit_classes: usize,
    pub dependency_cycles: Vec<Vec<String>>,
    pub estimated_async_methods: usize,
    pub blocking_call_sites: BTreeSet<String>,
    pub bundled_native_engine_classes: Vec<String>,
    pub pack200_entries: Vec<String>,
    pub nested_jars: Vec<String>,
    pub native_libs: Vec<String>,
    pub parse_warnings: Vec<String>,
    pub external_classes_by_category: BTreeMap<String, Vec<String>>,
    pub external_methods: BTreeSet<String>,
    pub external_fields: BTreeSet<String>,
}

pub fn audit_archive(archive: &LoadedArchive) -> AuditReport {
    let internal_classes: BTreeSet<&str> = archive
        .classes
        .iter()
        .map(|c| c.this_class.as_str())
        .collect();

    let mut interfaces = 0usize;
    let mut abstract_classes = 0usize;
    let mut total_fields = 0usize;
    let mut total_methods = 0usize;
    let mut native_methods = 0usize;
    let mut total_instructions = 0usize;
    let mut class_versions: BTreeMap<String, usize> = BTreeMap::new();
    let mut jsr_ret_methods = 0usize;
    let mut jsr_ret_instructions = 0usize;
    let mut invokedynamic_instructions = 0usize;
    let mut monitor_instructions = 0usize;
    let mut exception_handlers = 0usize;
    let mut irreducible_cfgs_normal = 0usize;
    let mut irreducible_cfgs_with_ex = 0usize;
    let mut reserved_keyword_names = 0usize;
    let mut clinit_classes = 0usize;

    let mut dep_graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut external_classes: BTreeSet<String> = BTreeSet::new();
    let mut external_methods: BTreeSet<String> = BTreeSet::new();
    let mut external_fields: BTreeSet<String> = BTreeSet::new();
    let mut blocking_call_sites: BTreeSet<String> = BTreeSet::new();
    let mut bundled_native_engine_classes: Vec<String> = Vec::new();

    // Reverse call graph for preliminary async propagation: callee -> set of callers
    type MethodKey = (String, String, String);
    let mut reverse_calls: BTreeMap<MethodKey, BTreeSet<MethodKey>> = BTreeMap::new();
    let mut async_seeds: BTreeSet<MethodKey> = BTreeSet::new();

    // Class hierarchy for virtual override propagation
    let mut subclasses: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut defined_methods: BTreeMap<String, BTreeSet<(String, String)>> = BTreeMap::new();

    for cf in &archive.classes {
        dep_graph.entry(cf.this_class.clone()).or_default();
        if let Some(sup) = &cf.super_class {
            subclasses
                .entry(sup.clone())
                .or_default()
                .push(cf.this_class.clone());
        }
        for iface in &cf.interfaces {
            subclasses
                .entry(iface.clone())
                .or_default()
                .push(cf.this_class.clone());
        }
        let mset = defined_methods.entry(cf.this_class.clone()).or_default();
        for m in &cf.methods {
            mset.insert((m.name.clone(), m.descriptor.clone()));
        }
    }

    let record_class_ref =
        |raw: &str, internal: &BTreeSet<&str>, external: &mut BTreeSet<String>| {
            if let Some(cls) = class_name_from_type_entry(raw)
                && !internal.contains(cls)
            {
                external.insert(cls.to_string());
            }
        };

    for cf in &archive.classes {
        *class_versions.entry(cf.java_version_label()).or_insert(0) += 1;

        if cf.access_flags.is_interface() {
            interfaces += 1;
        } else if cf.access_flags.is_abstract() {
            abstract_classes += 1;
        }

        if is_native_engine_package(&cf.this_class) {
            bundled_native_engine_classes.push(cf.this_class.clone());
        }

        let simple_cls = cf
            .this_class
            .rsplit('/')
            .next()
            .unwrap_or(cf.this_class.as_str());
        if is_js_ts_reserved(simple_cls) {
            reserved_keyword_names += 1;
        }

        if let Some(sup) = &cf.super_class {
            record_class_ref(sup, &internal_classes, &mut external_classes);
            if internal_classes.contains(sup.as_str()) {
                dep_graph
                    .entry(cf.this_class.clone())
                    .or_default()
                    .insert(sup.clone());
            }
        }
        for iface in &cf.interfaces {
            record_class_ref(iface, &internal_classes, &mut external_classes);
            if internal_classes.contains(iface.as_str()) {
                dep_graph
                    .entry(cf.this_class.clone())
                    .or_default()
                    .insert(iface.clone());
            }
        }

        for f in &cf.fields {
            total_fields += 1;
            if is_js_ts_reserved(&f.name) {
                reserved_keyword_names += 1;
            }
            if let Ok(ft) = parse_field_descriptor(&f.descriptor)
                && let Some(cls) = ft.referenced_class()
            {
                record_class_ref(cls, &internal_classes, &mut external_classes);
            }
        }

        for m in &cf.methods {
            total_methods += 1;
            if m.access_flags.is_native() {
                native_methods += 1;
            }
            if m.name == "<clinit>" {
                clinit_classes += 1;
            }
            if is_js_ts_reserved(&m.name) {
                reserved_keyword_names += 1;
            }
            if let Ok(md) = parse_method_descriptor(&m.descriptor) {
                for cls in md.referenced_classes() {
                    record_class_ref(cls, &internal_classes, &mut external_classes);
                }
            }

            let caller_key: MethodKey =
                (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());

            if let Some(code) = &m.code {
                total_instructions += code.instructions.len();
                exception_handlers += code.exception_table.len();

                for ex in &code.exception_table {
                    if let Some(ct) = &ex.catch_type {
                        record_class_ref(ct, &internal_classes, &mut external_classes);
                    }
                }

                if !cfg_check::is_cfg_reducible(code, false) {
                    irreducible_cfgs_normal += 1;
                }
                if !cfg_check::is_cfg_reducible(code, true) {
                    irreducible_cfgs_with_ex += 1;
                }

                let mut method_has_jsr = false;
                for ins in &code.instructions {
                    if ins.op.is_jsr_or_ret() {
                        jsr_ret_instructions += 1;
                        method_has_jsr = true;
                    }
                    match &ins.op {
                        Instruction::InvokeDynamic(_) => {
                            invokedynamic_instructions += 1;
                        }
                        Instruction::MonitorEnter | Instruction::MonitorExit => {
                            monitor_instructions += 1;
                        }
                        Instruction::GetStatic(idx)
                        | Instruction::PutStatic(idx)
                        | Instruction::GetField(idx)
                        | Instruction::PutField(idx) => {
                            if let Ok(fref) = cf.constant_pool.field_ref(*idx) {
                                record_class_ref(
                                    &fref.owner,
                                    &internal_classes,
                                    &mut external_classes,
                                );
                                if let Some(owner) = class_name_from_type_entry(&fref.owner) {
                                    if !internal_classes.contains(owner) {
                                        external_fields.insert(format!(
                                            "{owner}.{}:{}",
                                            fref.name, fref.descriptor
                                        ));
                                    } else if m.name == "<clinit>" && owner != cf.this_class {
                                        dep_graph
                                            .entry(cf.this_class.clone())
                                            .or_default()
                                            .insert(owner.to_string());
                                    }
                                }
                            }
                        }
                        Instruction::InvokeVirtual(idx)
                        | Instruction::InvokeSpecial(idx)
                        | Instruction::InvokeStatic(idx)
                        | Instruction::InvokeInterface { index: idx, .. } => {
                            if let Ok(mref) = cf.constant_pool.method_ref(*idx) {
                                record_class_ref(
                                    &mref.owner,
                                    &internal_classes,
                                    &mut external_classes,
                                );
                                if let Some(owner) = class_name_from_type_entry(&mref.owner) {
                                    if !internal_classes.contains(owner) {
                                        let sig =
                                            format!("{owner}.{}{}", mref.name, mref.descriptor);
                                        external_methods.insert(sig.clone());
                                        if is_blocking_jdk_call(owner, &mref.name, &mref.descriptor)
                                        {
                                            blocking_call_sites.insert(sig);
                                            async_seeds.insert(caller_key.clone());
                                        }
                                    } else {
                                        if m.name == "<clinit>" && owner != cf.this_class {
                                            dep_graph
                                                .entry(cf.this_class.clone())
                                                .or_default()
                                                .insert(owner.to_string());
                                        }
                                        let callee_key = (
                                            owner.to_string(),
                                            mref.name.clone(),
                                            mref.descriptor.clone(),
                                        );
                                        reverse_calls
                                            .entry(callee_key)
                                            .or_default()
                                            .insert(caller_key.clone());
                                    }
                                }
                            }
                        }
                        Instruction::New(idx)
                        | Instruction::ANewArray(idx)
                        | Instruction::CheckCast(idx)
                        | Instruction::InstanceOf(idx)
                        | Instruction::MultiANewArray { index: idx, .. } => {
                            if let Ok(raw) = cf.constant_pool.class_name(*idx) {
                                record_class_ref(raw, &internal_classes, &mut external_classes);
                                if m.name == "<clinit>"
                                    && let Some(cls) = class_name_from_type_entry(raw)
                                    && internal_classes.contains(cls)
                                    && cls != cf.this_class
                                {
                                    dep_graph
                                        .entry(cf.this_class.clone())
                                        .or_default()
                                        .insert(cls.to_string());
                                }
                            }
                        }
                        _ => {}
                    }
                }
                if method_has_jsr {
                    jsr_ret_methods += 1;
                }
            }
        }
    }

    // Fixed-point async propagation across internal call graph & subclass overrides
    let mut async_set: BTreeSet<MethodKey> = async_seeds.clone();
    let mut worklist: Vec<MethodKey> = async_seeds.into_iter().collect();
    while let Some(key) = worklist.pop() {
        // Propagate to callers
        if let Some(callers) = reverse_calls.get(&key) {
            for caller in callers {
                if async_set.insert(caller.clone()) {
                    worklist.push(caller.clone());
                }
            }
        }
        // Propagate to subclass overrides if non-constructor/non-clinit
        if key.1 != "<init>" && key.1 != "<clinit>" {
            let mut sub_stack = vec![key.0.as_str()];
            while let Some(cur) = sub_stack.pop() {
                if let Some(children) = subclasses.get(cur) {
                    for child in children {
                        sub_stack.push(child.as_str());
                        if let Some(mset) = defined_methods.get(child)
                            && mset.contains(&(key.1.clone(), key.2.clone()))
                        {
                            let override_key = (child.clone(), key.1.clone(), key.2.clone());
                            if async_set.insert(override_key.clone()) {
                                worklist.push(override_key);
                            }
                        }
                    }
                }
            }
        }
    }

    // Categorize external classes
    let mut external_classes_by_category: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for cls in external_classes {
        let cat = categorize_external_class(&cls).to_string();
        external_classes_by_category
            .entry(cat)
            .or_default()
            .push(cls);
    }

    let dependency_cycles = scc::find_cycles(&dep_graph);

    AuditReport {
        archive_path: archive.path.display().to_string(),
        total_classes: archive.classes.len(),
        interfaces,
        abstract_classes,
        total_fields,
        total_methods,
        native_methods,
        total_instructions,
        class_versions,
        jsr_ret_methods,
        jsr_ret_instructions,
        invokedynamic_instructions,
        monitor_instructions,
        exception_handlers,
        irreducible_cfgs_normal,
        irreducible_cfgs_with_ex,
        reserved_keyword_names,
        clinit_classes,
        dependency_cycles,
        estimated_async_methods: async_set.len(),
        blocking_call_sites,
        bundled_native_engine_classes,
        pack200_entries: archive.pack200_entries.clone(),
        nested_jars: archive.nested_jars.clone(),
        native_libs: archive.native_libs.clone(),
        parse_warnings: archive.parse_warnings.clone(),
        external_classes_by_category,
        external_methods,
        external_fields,
    }
}

/// Helper for computing the union of external APIs across multiple audit reports.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CorpusSummary {
    pub archives_audited: usize,
    pub reports: Vec<AuditReport>,
    pub union_external_classes_by_category: BTreeMap<String, Vec<String>>,
    pub union_external_methods: BTreeSet<String>,
    pub union_external_fields: BTreeSet<String>,
}

pub fn summarize_corpus(reports: Vec<AuditReport>) -> CorpusSummary {
    let mut cls_cats: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut union_methods = BTreeSet::new();
    let mut union_fields = BTreeSet::new();

    for r in &reports {
        for (cat, list) in &r.external_classes_by_category {
            let set = cls_cats.entry(cat.clone()).or_default();
            for c in list {
                set.insert(c.clone());
            }
        }
        union_methods.extend(r.external_methods.iter().cloned());
        union_fields.extend(r.external_fields.iter().cloned());
    }

    let union_external_classes_by_category = cls_cats
        .into_iter()
        .map(|(k, v)| (k, v.into_iter().collect()))
        .collect();

    CorpusSummary {
        archives_audited: reports.len(),
        reports,
        union_external_classes_by_category,
        union_external_methods: union_methods,
        union_external_fields: union_fields,
    }
}

pub fn count_methods_in_class(cf: &ClassFile) -> usize {
    cf.methods.len()
}
