use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Returns the canonical exported TypeScript identifier inside the Java-package runtime file
/// (e.g. `java/nio/ByteBuffer` -> `"ByteBuffer"`, `javax/sound/sampled/DataLine$Info` -> `"DataLine_Info"`).
pub fn jdk_export_name(internal_name: &str) -> String {
    internal_name
        .rsplit('/')
        .next()
        .unwrap_or(internal_name)
        .replace('$', "_")
}

/// Returns the module subpath matching the Java package hierarchy
/// (e.g. `java/nio/ByteBuffer` -> `"java/nio/ByteBuffer"`,
/// `javax/media/opengl/glu/GLU` -> `"javax/media/opengl/glu/GLU"`).
pub fn jdk_module_subpath(internal_name: &str) -> String {
    internal_name.replace('$', "_")
}

pub use lazarus_mapping::is_emitted_js_global;

/// Qualifies a colliding JDK class name using its capitalized parent package segment
/// (e.g. `java/io/File` -> `IoFile`, `java/lang/Number` -> `LangNumber`,
/// `java/awt/DisplayMode` -> `AwtDisplayMode`) without any `J` prefix.
fn qualify_jdk_name(internal_name: &str, simple: &str, occupied: &HashSet<String>) -> String {
    let pkg_seg = internal_name.rsplit('/').nth(1).unwrap_or("Std");
    let mut chars = pkg_seg.chars();
    let cap = match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Std".to_string(),
    };
    let mut candidate = format!("{cap}{simple}");
    while is_emitted_js_global(&candidate) || occupied.contains(&candidate) {
        candidate.push('$');
    }
    candidate
}

/// Maps an external JVM internal class name to its local TypeScript *value* symbol
/// (e.g. `java/lang/Object` -> `Object`, `java/lang/String` -> `StringOps`,
/// `java/awt/Graphics` -> `Graphics`, `java/net/URL` -> `URL`).
pub fn jdk_ts_value_symbol(internal_name: &str, occupied: &HashSet<String>) -> String {
    match internal_name {
        "java/lang/Object" => "Object".to_string(),
        "java/lang/String" => "StringOps".to_string(),
        other => jdk_ts_symbol(other, occupied),
    }
}

/// Maps an external JVM internal class name (e.g. `java/awt/Graphics`) to its local
/// TypeScript identifier in emitted modules (bare name by default; package-qualified like
/// `IoFile` / `LangNumber` only when colliding with an emitted JS global or internal class).
pub fn jdk_ts_symbol(internal_name: &str, occupied: &HashSet<String>) -> String {
    match internal_name {
        "java/lang/Object" => "unknown".to_string(),
        "java/lang/String" => "string".to_string(),
        other => {
            let simple = jdk_export_name(other);
            if is_emitted_js_global(&simple) || occupied.contains(&simple) {
                qualify_jdk_name(other, &simple, occupied)
            } else {
                simple
            }
        }
    }
}

/// Returns true if the given JDK class is modeled as a TypeScript `interface` rather than a `class`.
pub fn is_jdk_interface(internal_name: &str) -> bool {
    is_jdk_runtime_interface(internal_name)
        || matches!(
            internal_name,
            "java/lang/Runnable"
                | "java/lang/management/GarbageCollectorMXBean"
                | "java/lang/annotation/Annotation"
                | "java/lang/CharSequence"
                | "java/lang/Iterable"
                | "java/util/concurrent/BlockingQueue"
                | "java/util/concurrent/Callable"
                | "java/util/concurrent/ThreadFactory"
                | "java/util/concurrent/ExecutorService"
                | "java/util/concurrent/ScheduledExecutorService"
                | "java/security/PrivilegedAction"
                | "java/security/spec/ECField"
                | "java/util/Comparator"
                | "java/util/Iterator"
                | "java/util/ListIterator"
                | "java/util/Enumeration"
                | "java/util/Collection"
                | "java/util/List"
                | "java/util/Set"
                | "java/util/Map"
                | "java/util/Queue"
                | "java/awt/Shape"
                | "java/awt/datatransfer/Transferable"
                | "java/awt/event/ActionListener"
                | "java/awt/event/FocusListener"
                | "java/awt/event/KeyListener"
                | "java/awt/event/MouseListener"
                | "java/awt/event/MouseMotionListener"
                | "java/awt/event/MouseWheelListener"
                | "java/awt/event/WindowListener"
                | "java/awt/image/ImageConsumer"
                | "java/awt/image/ImageObserver"
                | "java/awt/image/ImageProducer"
                | "javax/sound/midi/Receiver"
                | "javax/sound/midi/Sequencer"
                | "javax/sound/midi/Transmitter"
        )
}

/// Interfaces whose runtime modules export a nominal JVM interface token for casts.
pub fn is_jdk_runtime_interface(name: &str) -> bool {
    matches!(
        name,
        "java/lang/Comparable"
            | "java/util/Map$Entry"
            | "java/util/concurrent/Future"
            | "java/security/interfaces/ECPrivateKey"
            | "java/security/interfaces/ECPublicKey"
    )
}

/// Returns true if the given JVM internal class belongs to JOGL (`javax.media.opengl.*` or
/// `com.sun.opengl.*`). Only revisions referencing JOGL classes initialize `@lazarus/rt/gpu`.
pub fn is_jogl_class(internal_name: &str) -> bool {
    internal_name.starts_with("javax/media/opengl/") || internal_name.starts_with("com/sun/opengl/")
}

/// Tracks value & type imports needed by a single emitted `.ts` module so we emit
/// clean `verbatimModuleSyntax`-compliant imports.
#[derive(Debug, Default)]
pub struct ImportCollector {
    pub jvm_values: BTreeSet<String>,
    pub jvm_types: BTreeSet<String>,
    /// External Java/JOGL runtime classes referenced as runtime values (JVM internal names).
    pub ext_values: BTreeSet<String>,
    /// External Java/JOGL runtime classes referenced only in type positions (JVM internal names).
    pub ext_types: BTreeSet<String>,
    pub wasm_values: BTreeSet<String>,
    /// Values imported from the JNI bridge (`std/jvm/jni`), only by classes with native methods.
    pub jni_values: BTreeSet<String>,
    /// Module-level declarations emitted before the class, by name (one `JniMethod` per native).
    pub module_decls: BTreeMap<String, String>,
    /// Internal classes referenced as runtime values (`obf_name`)
    pub internal_values: BTreeSet<String>,
    /// Internal classes referenced only in type positions (`obf_name`)
    pub internal_types: BTreeSet<String>,
    pub self_obf_class: String,
    /// Internal class `ts_name`s in the project so JDK imports only alias on real name clashes.
    pub occupied_names: HashSet<String>,
}

impl ImportCollector {
    pub fn new(self_obf_class: String, occupied_names: HashSet<String>) -> Self {
        Self {
            self_obf_class,
            occupied_names,
            ..Default::default()
        }
    }

    pub fn jdk_symbol(&self, internal_name: &str) -> String {
        jdk_ts_symbol(internal_name, &self.occupied_names)
    }

    pub fn jdk_value_symbol(&self, internal_name: &str) -> String {
        jdk_ts_value_symbol(internal_name, &self.occupied_names)
    }

    pub fn use_jvm_val(&mut self, sym: &str) {
        self.jvm_values.insert(sym.to_string());
    }

    pub fn use_jvm_type(&mut self, sym: &str) {
        self.jvm_types.insert(sym.to_string());
    }

    pub fn use_wasm_val(&mut self, sym: &str) {
        self.wasm_values.insert(sym.to_string());
    }

    pub fn use_jni_val(&mut self, sym: &str) {
        self.jni_values.insert(sym.to_string());
    }

    pub fn use_jdk_val(&mut self, internal_name: &str) {
        if internal_name == "java/lang/String" {
            self.use_jvm_val("StringOps");
            return;
        }
        if internal_name == "java/lang/Object" {
            // Native JS Object -- no runtime import needed
            return;
        }
        self.ext_values.insert(internal_name.to_string());
    }

    pub fn use_jdk_type(&mut self, internal_name: &str) {
        if internal_name == "java/lang/String" || internal_name == "java/lang/Object" {
            return;
        }
        self.ext_types.insert(internal_name.to_string());
    }

    pub fn use_internal_val(&mut self, obf_name: &str) {
        if obf_name != self.self_obf_class {
            self.internal_values.insert(obf_name.to_string());
        }
    }

    pub fn use_internal_type(&mut self, obf_name: &str) {
        if obf_name != self.self_obf_class {
            self.internal_types.insert(obf_name.to_string());
        }
    }
}
