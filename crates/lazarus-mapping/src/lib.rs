pub mod tsv;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lazarus_classfile::ClassFile;
use lazarus_hierarchy::is_js_ts_reserved;
use serde::{Deserialize, Serialize};

pub use tsv::{
    AppletParam, ClassMapping, FieldMapping, JniMapping, LocalMapping, MappingError, MappingSet,
    MethodMapping, Result,
};

/// Member key `(obf_class, obf_name, obf_descriptor)`.
pub type MemberKey = (String, String, String);

/// Resolved TypeScript identifier and metadata for a decompiled class.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedClass {
    pub obf_name: String,
    /// Full mapped path (e.g. `client/Client` or `class_1`).
    pub mapped_path: String,
    /// Simple TS class identifier (last path segment, keyword-safe).
    pub ts_name: String,
    pub provenance: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedField {
    pub obf_owner: String,
    pub obf_name: String,
    pub obf_descriptor: String,
    pub ts_name: String,
    /// Optional target class/package path specified in the mapping file to relocate this static field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_class: Option<String>,
    pub provenance: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedMethod {
    pub obf_owner: String,
    pub obf_name: String,
    pub obf_descriptor: String,
    pub ts_name: String,
    /// Optional target class/package path specified in the mapping file to relocate this static method.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_class: Option<String>,
    /// True if this method overrides a method on a superclass (internal or JDK)
    /// and therefore needs the TypeScript `override` modifier.
    pub is_override: bool,
    /// True if this method implements/overrides a JDK superclass or interface method.
    pub is_jdk_override: bool,
    /// True for `static` methods (used to detect static members that hide a superclass static).
    #[serde(default)]
    pub is_static: bool,
    pub param_names: BTreeMap<u16, String>,
    pub local_names: BTreeMap<u16, String>,
    /// Every `local` mapping row as `(slot, start, name)`: one per variable, whereas
    /// `local_names` only keeps the first name of each slot.
    #[serde(default)]
    pub local_webs: Vec<(u16, u32, String)>,
    pub provenance: String,
}

#[derive(Debug, Clone, Default)]
pub struct NameResolver {
    pub classes: BTreeMap<String, ResolvedClass>,
    pub fields: BTreeMap<MemberKey, ResolvedField>,
    pub methods: BTreeMap<MemberKey, ResolvedMethod>,
    /// Lookup `(obf_class, obf_super)` for internal classes.
    super_map: BTreeMap<String, Option<String>>,
    /// Interfaces implemented by each internal class.
    iface_map: BTreeMap<String, Vec<String>>,
}

impl NameResolver {
    /// Build a complete pure-Fernflower + mapping-file name resolution table over all classes in a JAR.
    ///
    /// Rules:
    /// 1. Every unmapped class receives deterministic Fernflower naming (`class_1`, `class_2`, ...).
    /// 2. Every unmapped field receives deterministic Fernflower naming (`field_1`, `field_2`, ...).
    /// 3. Methods that override a JDK superclass or interface method (e.g. `Applet.init`,
    ///    `Applet.paint`, `Runnable.run`, `KeyListener.keyPressed`, `Object.toString`) preserve
    ///    their exact JDK name so the browser runtime can invoke them polymorphically.
    /// 4. Constructors (`<init>`) receive `$init_0`, `$init_1`, ... per class (so overloaded
    ///    constructors and pre-`super()` bytecode work cleanly in TypeScript).
    /// 5. Static initializers (`<clinit>`) are always `$clinit`.
    /// 6. Virtual method hierarchies share a single resolved name across all overrides, and
    ///    subclasses automatically receive `is_override = true` for `noImplicitOverride`.
    /// 7. Every class, field, and method carries its exact obfuscated provenance string.
    pub fn build(classes: &[ClassFile], mappings: &MappingSet) -> Self {
        let mut resolver = Self::default();
        let class_by_name: BTreeMap<&str, &ClassFile> =
            classes.iter().map(|c| (c.this_class.as_str(), c)).collect();

        for cf in classes {
            resolver
                .super_map
                .insert(cf.this_class.clone(), cf.super_class.clone());
            resolver
                .iface_map
                .insert(cf.this_class.clone(), cf.interfaces.clone());
        }

        // 1. Resolve class names (deterministic sorted order)
        let mut next_class_id = 1usize;
        let mut used_class_paths: HashSet<String> = HashSet::new();
        for cf in classes {
            let obf = &cf.this_class;
            let raw_mapped = mappings
                .classes
                .get(obf)
                .map(|cm| cm.mapped_name.clone())
                .filter(|s| !s.is_empty());

            let mapped_path = match raw_mapped {
                Some(path) => sanitize_class_path(&path),
                None => {
                    let id = next_class_id;
                    next_class_id += 1;
                    format!("class_{id}")
                }
            };

            let mapped_path = deduplicate_path(mapped_path, &mut used_class_paths);
            let mut ts_name = mapped_path
                .rsplit('/')
                .next()
                .unwrap_or(&mapped_path)
                .to_string();
            // Escape internal classes that would shadow core runtime helper objects.
            if is_runtime_shim_ident(&ts_name) {
                ts_name.push('$');
            }

            resolver.classes.insert(
                obf.clone(),
                ResolvedClass {
                    obf_name: obf.clone(),
                    mapped_path,
                    ts_name,
                    provenance: format!("obf: {obf}"),
                },
            );
        }

        // 2. Resolve fields (avoid colliding with inherited fields of different types or static/instance clashes)
        let mut next_field_id = 1usize;
        let mut used_field_names_per_class: HashMap<String, HashSet<String>> = HashMap::new();
        for cf in classes {
            let used = used_field_names_per_class
                .entry(cf.this_class.clone())
                .or_default();
            for f in &cf.fields {
                let fm_opt = mappings
                    .classes
                    .get(&cf.this_class)
                    .and_then(|cm| cm.fields.get(&(f.name.clone(), f.descriptor.clone())));
                let raw_mapped = fm_opt
                    .map(|fm| fm.mapped_name.clone())
                    .filter(|s| !s.is_empty());
                let target_class = fm_opt
                    .and_then(|fm| fm.target_class.as_deref())
                    .filter(|s| !s.is_empty())
                    .map(sanitize_class_path);

                let base = match raw_mapped {
                    Some(name) => sanitize_member_ident(&name),
                    None => {
                        let id = next_field_id;
                        next_field_id += 1;
                        format!("field_{id}")
                    }
                };

                let ts_name = deduplicate_member(base, &f.descriptor, used);
                resolver.fields.insert(
                    (cf.this_class.clone(), f.name.clone(), f.descriptor.clone()),
                    ResolvedField {
                        obf_owner: cf.this_class.clone(),
                        obf_name: f.name.clone(),
                        obf_descriptor: f.descriptor.clone(),
                        ts_name,
                        target_class,
                        provenance: format!("obf: {}.{}:{}", cf.this_class, f.name, f.descriptor),
                    },
                );
            }
        }

        // 3. Partition virtual methods into override groups (Union-Find over internal inheritance)
        // A method is virtual if it is non-static, non-private, non-<init>, non-<clinit>.
        let mut virtual_methods: Vec<MemberKey> = Vec::new();
        let mut virtual_index: HashMap<MemberKey, usize> = HashMap::new();
        for cf in classes {
            for m in &cf.methods {
                if is_virtual_method(m) {
                    let key = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
                    let idx = virtual_methods.len();
                    virtual_methods.push(key.clone());
                    virtual_index.insert(key, idx);
                }
            }
        }

        let mut dsu: Vec<usize> = (0..virtual_methods.len()).collect();
        fn dsu_find(dsu: &mut [usize], mut x: usize) -> usize {
            while dsu[x] != x {
                dsu[x] = dsu[dsu[x]];
                x = dsu[x];
            }
            x
        }
        fn dsu_union(dsu: &mut [usize], a: usize, b: usize) {
            let ra = dsu_find(dsu, a);
            let rb = dsu_find(dsu, b);
            if ra != rb {
                dsu[rb] = ra;
            }
        }

        // Union any virtual method with matching (name, descriptor) in its superclasses/interfaces
        for (idx, (cls, name, desc)) in virtual_methods.iter().enumerate() {
            let ancestors = resolver.all_ancestors(cls);
            for anc in ancestors {
                if let Some(&anc_idx) = virtual_index.get(&(anc, name.clone(), desc.clone())) {
                    dsu_union(&mut dsu, idx, anc_idx);
                }
            }
        }

        // Group members by DSU root
        let mut groups: BTreeMap<usize, Vec<MemberKey>> = BTreeMap::new();
        for (idx, key) in virtual_methods.iter().enumerate() {
            let root = dsu_find(&mut dsu, idx);
            groups.entry(root).or_default().push(key.clone());
        }

        // Assign one name per virtual group
        let mut group_name: HashMap<usize, (String, bool)> = HashMap::new();
        let mut next_method_id = 1usize;

        for (root, members) in &groups {
            // Check if ANY member in the group overrides a JDK superclass/interface method
            let mut jdk_override = false;
            for (cls, name, desc) in members {
                if resolver.overrides_jdk_method(cls, name, desc) {
                    jdk_override = true;
                    break;
                }
            }

            if jdk_override {
                let (_, orig_name, _) = &members[0];
                group_name.insert(*root, (orig_name.clone(), true));
                continue;
            }

            // Otherwise check if ANY member in the group has a mapping
            let mapped = members.iter().find_map(|(cls, name, desc)| {
                mappings
                    .classes
                    .get(cls)
                    .and_then(|cm| cm.methods.get(&(name.clone(), desc.clone())))
                    .map(|mm| mm.mapped_name.clone())
                    .filter(|s| !s.is_empty())
            });

            let chosen = match mapped {
                Some(name) => sanitize_member_ident(&name),
                None => {
                    let id = next_method_id;
                    next_method_id += 1;
                    format!("method_{id}")
                }
            };
            group_name.insert(*root, (chosen, false));
        }

        // 4. Resolve every method across all classes
        let mut used_method_names_per_class: HashMap<String, HashSet<String>> = HashMap::new();
        for cf in classes {
            let used = used_method_names_per_class
                .entry(cf.this_class.clone())
                .or_default();
            // Also reserve field names in this class so TS never gets a field/method collision
            if let Some(fnames) = used_field_names_per_class.get(&cf.this_class) {
                used.extend(fnames.iter().cloned());
            }

            let mut ctor_counter = 0usize;
            for m in &cf.methods {
                let key = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
                let mm_opt = mappings
                    .classes
                    .get(&cf.this_class)
                    .and_then(|cm| cm.methods.get(&(m.name.clone(), m.descriptor.clone())));

                let (ts_name, is_override, is_jdk_override) = if m.name == "<clinit>" {
                    ("$clinit".to_string(), false, false)
                } else if m.name == "<init>" {
                    let cls_ts = &resolver.classes[&cf.this_class].ts_name;
                    let name = format!("$init_{cls_ts}_{ctor_counter}");
                    ctor_counter += 1;
                    (name, false, false)
                } else if let Some(&vidx) = virtual_index.get(&key) {
                    let root = dsu_find(&mut dsu, vidx);
                    let (base_name, is_jdk) = group_name[&root].clone();
                    // Does a superclass (internal or JDK) define this same (name, descriptor)?
                    let has_internal_super = resolver
                        .superclass_chain(&cf.this_class)
                        .into_iter()
                        .any(|sup| {
                            class_by_name.get(sup.as_str()).is_some_and(|scf| {
                                scf.methods.iter().any(|sm| {
                                    is_virtual_method(sm)
                                        && sm.name == m.name
                                        && sm.descriptor == m.descriptor
                                })
                            })
                        });
                    let has_jdk_super = resolver.overrides_jdk_superclass_method(
                        &cf.this_class,
                        &m.name,
                        &m.descriptor,
                    );
                    let is_ov = has_internal_super || has_jdk_super;

                    let final_name = if is_jdk || is_ov {
                        used.insert(base_name.clone());
                        base_name
                    } else {
                        deduplicate_member(base_name, &m.descriptor, used)
                    };
                    (final_name, is_ov, is_jdk)
                } else {
                    // Static or private method
                    let base = match mm_opt
                        .map(|mm| mm.mapped_name.clone())
                        .filter(|s| !s.is_empty())
                    {
                        Some(name) => sanitize_member_ident(&name),
                        None => {
                            let id = next_method_id;
                            next_method_id += 1;
                            format!("method_{id}")
                        }
                    };
                    let final_name = deduplicate_member(base, &m.descriptor, used);
                    (final_name, false, false)
                };

                let param_names = mm_opt.map(|mm| mm.params.clone()).unwrap_or_default();
                let local_names = mm_opt.map(|mm| mm.locals.clone()).unwrap_or_default();
                let local_webs = mm_opt
                    .map(|mm| {
                        mm.local_entries
                            .iter()
                            .map(|e| (e.slot, e.start, e.mapped_name.clone()))
                            .collect()
                    })
                    .unwrap_or_default();

                let target_class = mm_opt
                    .and_then(|mm| mm.target_class.as_deref())
                    .filter(|s| !s.is_empty())
                    .map(sanitize_class_path);

                resolver.methods.insert(
                    key,
                    ResolvedMethod {
                        obf_owner: cf.this_class.clone(),
                        obf_name: m.name.clone(),
                        obf_descriptor: m.descriptor.clone(),
                        ts_name,
                        target_class,
                        is_override,
                        is_jdk_override,
                        is_static: m.access_flags.is_static(),
                        param_names,
                        local_names,
                        local_webs,
                        provenance: format!("obf: {}.{}{}", cf.this_class, m.name, m.descriptor),
                    },
                );
            }
        }

        resolver
    }

    /// Resolve a field access `(owner, name, desc)`, walking up the internal superclass chain
    /// if the field is inherited from a superclass.
    pub fn resolve_field(&self, owner: &str, name: &str, desc: &str) -> Option<&ResolvedField> {
        let mut cur = Some(owner.to_string());
        while let Some(cls) = cur {
            let key = (cls.clone(), name.to_string(), desc.to_string());
            if let Some(rf) = self.fields.get(&key) {
                return Some(rf);
            }
            cur = self.super_map.get(&cls).and_then(|s| s.clone());
        }
        None
    }

    /// Resolve a method call `(owner, name, desc)`, walking up internal superclasses/interfaces.
    pub fn resolve_method(&self, owner: &str, name: &str, desc: &str) -> Option<&ResolvedMethod> {
        let key = (owner.to_string(), name.to_string(), desc.to_string());
        if let Some(rm) = self.methods.get(&key) {
            return Some(rm);
        }
        for anc in self.all_ancestors(owner) {
            let akey = (anc, name.to_string(), desc.to_string());
            if let Some(rm) = self.methods.get(&akey) {
                return Some(rm);
            }
        }
        None
    }

    pub fn resolve_class(&self, obf_name: &str) -> Option<&ResolvedClass> {
        self.classes.get(obf_name)
    }

    /// Generate a mapping skeleton pre-filled with the resolved Fernflower/mapped names.
    pub fn export_skeleton(&self, classes: &[ClassFile]) -> MappingSet {
        let mut set = MappingSet::empty();
        for cf in classes {
            let rc = &self.classes[&cf.this_class];
            let cm = set.classes.entry(cf.this_class.clone()).or_default();
            cm.mapped_name = rc.mapped_path.clone();
            for f in &cf.fields {
                let rf =
                    &self.fields[&(cf.this_class.clone(), f.name.clone(), f.descriptor.clone())];
                cm.fields.insert(
                    (f.name.clone(), f.descriptor.clone()),
                    FieldMapping {
                        mapped_name: rf.ts_name.clone(),
                        target_class: rf.target_class.clone(),
                        comment: None,
                    },
                );
            }
            for m in &cf.methods {
                if m.name == "<init>" || m.name == "<clinit>" {
                    continue;
                }
                let rm =
                    &self.methods[&(cf.this_class.clone(), m.name.clone(), m.descriptor.clone())];
                if rm.is_jdk_override {
                    continue;
                }
                cm.methods.insert(
                    (m.name.clone(), m.descriptor.clone()),
                    MethodMapping {
                        mapped_name: rm.ts_name.clone(),
                        target_class: rm.target_class.clone(),
                        params: rm.param_names.clone(),
                        locals: rm.local_names.clone(),
                        ..Default::default()
                    },
                );
            }
        }
        set
    }

    /// Strict superclass chain (excluding `cls` itself, including external JDK superclasses).
    pub fn superclass_chain(&self, cls: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut cur = self.super_map.get(cls).and_then(|s| s.clone());
        let mut seen = HashSet::new();
        while let Some(sup) = cur {
            if !seen.insert(sup.clone()) {
                break;
            }
            out.push(sup.clone());
            cur = self.super_map.get(&sup).and_then(|s| s.clone());
        }
        out
    }

    /// All ancestor classes & interfaces (excluding `cls` itself).
    pub fn all_ancestors(&self, cls: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = Vec::new();
        let mut seen = BTreeSet::new();
        if let Some(Some(sup)) = self.super_map.get(cls) {
            stack.push(sup.clone());
        }
        if let Some(ifaces) = self.iface_map.get(cls) {
            for i in ifaces {
                stack.push(i.clone());
            }
        }
        while let Some(cur) = stack.pop() {
            if !seen.insert(cur.clone()) {
                continue;
            }
            out.push(cur.clone());
            if let Some(Some(sup)) = self.super_map.get(&cur) {
                stack.push(sup.clone());
            }
            if let Some(ifaces) = self.iface_map.get(&cur) {
                for i in ifaces {
                    stack.push(i.clone());
                }
            }
        }
        out
    }

    fn overrides_jdk_method(&self, cls: &str, name: &str, desc: &str) -> bool {
        if is_java_object_method(name, desc) {
            return true;
        }
        for anc in self.all_ancestors(cls) {
            if is_known_jdk_method(&anc, name, desc) {
                return true;
            }
        }
        false
    }

    fn overrides_jdk_superclass_method(&self, cls: &str, name: &str, desc: &str) -> bool {
        for sup in self.superclass_chain(cls) {
            if is_known_jdk_superclass_method(&sup, name, desc) {
                return true;
            }
        }
        false
    }
}

fn is_virtual_method(m: &lazarus_classfile::MethodInfo) -> bool {
    !m.access_flags.is_static()
        && !m.access_flags.is_private()
        && m.name != "<init>"
        && m.name != "<clinit>"
}

fn is_java_object_method(name: &str, desc: &str) -> bool {
    matches!(
        (name, desc),
        ("toString", "()Ljava/lang/String;")
            | ("equals", "(Ljava/lang/Object;)Z")
            | ("hashCode", "()I")
            | ("clone", "()Ljava/lang/Object;")
            | ("finalize", "()V")
    )
}

fn is_known_jdk_superclass_method(sup: &str, name: &str, desc: &str) -> bool {
    match sup {
        "javax/swing/filechooser/FileFilter" => matches!(
            (name, desc),
            ("accept", "(Ljava/io/File;)Z") | ("getDescription", "()Ljava/lang/String;")
        ),
        "java/util/AbstractQueue" => matches!(
            (name, desc),
            ("offer" | "contains" | "remove", "(Ljava/lang/Object;)Z")
                | ("peek" | "poll", "()Ljava/lang/Object;")
                | ("toArray", "()[Ljava/lang/Object;")
                | ("iterator", "()Ljava/util/Iterator;")
                | ("size", "()I")
        ),
        "java/applet/Applet" => matches!(
            (name, desc),
            ("init", "()V")
                | ("start", "()V")
                | ("stop", "()V")
                | ("destroy", "()V")
                | ("paint", "(Ljava/awt/Graphics;)V")
                | ("update", "(Ljava/awt/Graphics;)V")
                | ("getGraphics", "()Ljava/awt/Graphics;")
                | ("getParameter", "(Ljava/lang/String;)Ljava/lang/String;")
                | ("getCodeBase", "()Ljava/net/URL;")
                | ("getDocumentBase", "()Ljava/net/URL;")
                | ("getAppletContext", "()Ljava/applet/AppletContext;")
                | ("repaint", "()V")
                | ("resize", "(II)V")
        ),
        "java/awt/Frame" | "java/awt/Window" | "java/awt/Container" | "java/awt/Component"
        | "java/awt/Canvas" => matches!(
            (name, desc),
            ("paint", "(Ljava/awt/Graphics;)V")
                | ("update", "(Ljava/awt/Graphics;)V")
                | ("getGraphics", "()Ljava/awt/Graphics;")
                | ("repaint", "()V")
                | ("resize", "(II)V")
                | ("show", "()V")
                | ("toFront", "()V")
        ),
        "java/lang/Thread" => matches!((name, desc), ("run", "()V") | ("start", "()V")),
        "java/io/InputStream" => matches!(
            (name, desc),
            ("read", "()I")
                | ("read", "([B)I")
                | ("read", "([BII)I")
                | ("available", "()I")
                | ("close", "()V")
        ),
        "java/io/OutputStream" => matches!(
            (name, desc),
            ("write", "(I)V")
                | ("write", "([B)V")
                | ("write", "([BII)V")
                | ("flush", "()V")
                | ("close", "()V")
        ),
        _ => false,
    }
}

fn is_known_jdk_method(anc: &str, name: &str, desc: &str) -> bool {
    if is_known_jdk_superclass_method(anc, name, desc) {
        return true;
    }
    match anc {
        "java/lang/Iterable" => (name, desc) == ("iterator", "()Ljava/util/Iterator;"),
        "java/util/Iterator" => matches!(
            (name, desc),
            ("hasNext", "()Z") | ("next", "()Ljava/lang/Object;") | ("remove", "()V")
        ),
        "java/util/Collection" => matches!(
            (name, desc),
            ("iterator", "()Ljava/util/Iterator;")
                | ("toArray", "()[Ljava/lang/Object;")
                | ("size", "()I")
        ),
        "java/lang/Runnable" => (name, desc) == ("run", "()V"),
        "java/awt/event/KeyListener" => matches!(
            (name, desc),
            ("keyPressed", "(Ljava/awt/event/KeyEvent;)V")
                | ("keyReleased", "(Ljava/awt/event/KeyEvent;)V")
                | ("keyTyped", "(Ljava/awt/event/KeyEvent;)V")
        ),
        "java/awt/event/MouseListener" => matches!(
            (name, desc),
            ("mouseClicked", "(Ljava/awt/event/MouseEvent;)V")
                | ("mouseEntered", "(Ljava/awt/event/MouseEvent;)V")
                | ("mouseExited", "(Ljava/awt/event/MouseEvent;)V")
                | ("mousePressed", "(Ljava/awt/event/MouseEvent;)V")
                | ("mouseReleased", "(Ljava/awt/event/MouseEvent;)V")
        ),
        "java/awt/event/MouseMotionListener" => matches!(
            (name, desc),
            ("mouseDragged", "(Ljava/awt/event/MouseEvent;)V")
                | ("mouseMoved", "(Ljava/awt/event/MouseEvent;)V")
        ),
        "java/awt/event/MouseWheelListener" => {
            (name, desc) == ("mouseWheelMoved", "(Ljava/awt/event/MouseWheelEvent;)V")
        }
        "java/awt/event/FocusListener" => matches!(
            (name, desc),
            ("focusGained", "(Ljava/awt/event/FocusEvent;)V")
                | ("focusLost", "(Ljava/awt/event/FocusEvent;)V")
        ),
        "java/awt/event/WindowListener" => matches!(
            (name, desc),
            ("windowActivated", "(Ljava/awt/event/WindowEvent;)V")
                | ("windowClosed", "(Ljava/awt/event/WindowEvent;)V")
                | ("windowClosing", "(Ljava/awt/event/WindowEvent;)V")
                | ("windowDeactivated", "(Ljava/awt/event/WindowEvent;)V")
                | ("windowDeiconified", "(Ljava/awt/event/WindowEvent;)V")
                | ("windowIconified", "(Ljava/awt/event/WindowEvent;)V")
                | ("windowOpened", "(Ljava/awt/event/WindowEvent;)V")
        ),
        "java/awt/image/ImageProducer" => matches!(
            (name, desc),
            ("addConsumer", "(Ljava/awt/image/ImageConsumer;)V")
                | ("isConsumer", "(Ljava/awt/image/ImageConsumer;)Z")
                | ("removeConsumer", "(Ljava/awt/image/ImageConsumer;)V")
                | (
                    "requestTopDownLeftRightResend",
                    "(Ljava/awt/image/ImageConsumer;)V"
                )
                | ("startProduction", "(Ljava/awt/image/ImageConsumer;)V")
        ),
        "java/awt/image/ImageObserver" => {
            (name, desc) == ("imageUpdate", "(Ljava/awt/Image;IIIII)Z")
        }
        "java/lang/Comparable" => (name, desc) == ("compareTo", "(Ljava/lang/Object;)I"),
        "java/util/Comparator" => {
            (name, desc) == ("compare", "(Ljava/lang/Object;Ljava/lang/Object;)I")
        }
        _ => false,
    }
}

pub fn sanitize_member_ident(raw: &str) -> String {
    let mut s: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '$' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if s.is_empty() || s.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        s.insert(0, '_');
    }
    if is_js_ts_reserved(&s)
        || matches!(
            s.as_str(),
            "constructor" | "prototype" | "__proto__" | "hasOwnProperty" | "valueOf"
        )
    {
        s.push('$');
    }
    s
}

/// Core runtime helper namespaces imported by bare name into emitted modules.
fn is_runtime_shim_ident(s: &str) -> bool {
    matches!(s, "ObjectOps" | "StringOps" | "ThrowableOps")
}

fn sanitize_class_path(raw: &str) -> String {
    raw.split('/')
        .map(sanitize_member_ident)
        .collect::<Vec<_>>()
        .join("/")
}

fn deduplicate_path(base: String, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let mut n = 2usize;
    loop {
        let candidate = format!("{base}_{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
        n += 1;
    }
}

fn deduplicate_member(base: String, descriptor: &str, used: &mut HashSet<String>) -> String {
    if used.insert(base.clone()) {
        return base;
    }
    let tag = short_descriptor_tag(descriptor);
    let candidate = format!("{base}_{tag}");
    if used.insert(candidate.clone()) {
        return candidate;
    }
    let mut n = 2usize;
    loop {
        let numbered = format!("{candidate}_{n}");
        if used.insert(numbered.clone()) {
            return numbered;
        }
        n += 1;
    }
}

fn short_descriptor_tag(desc: &str) -> String {
    let mut out = String::new();
    let mut in_obj = false;
    for c in desc.chars() {
        if in_obj {
            if c == ';' {
                in_obj = false;
            }
            continue;
        }
        match c {
            '(' | ')' => {}
            '[' => out.push('A'),
            'L' => {
                out.push('L');
                in_obj = true;
            }
            'B' | 'C' | 'D' | 'F' | 'I' | 'J' | 'S' | 'Z' | 'V' => out.push(c),
            _ => {}
        }
    }
    if out.is_empty() { "m".to_string() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::{AccessFlags, ClassFile, ConstantPool, FieldInfo, MethodInfo};

    fn dummy_class(
        name: &str,
        sup: Option<&str>,
        ifaces: Vec<&str>,
        methods: Vec<(&str, &str)>,
    ) -> ClassFile {
        ClassFile {
            minor_version: 3,
            major_version: 45,
            constant_pool: ConstantPool { entries: vec![] },
            access_flags: AccessFlags(AccessFlags::PUBLIC),
            this_class: name.to_string(),
            super_class: sup.map(str::to_string),
            interfaces: ifaces.into_iter().map(str::to_string).collect(),
            fields: vec![FieldInfo {
                access_flags: AccessFlags(AccessFlags::PUBLIC),
                name: "in".to_string(),
                descriptor: "I".to_string(),
                constant_value: None,
                signature: None,
            }],
            methods: methods
                .into_iter()
                .map(|(n, d)| MethodInfo {
                    access_flags: AccessFlags(AccessFlags::PUBLIC),
                    name: n.to_string(),
                    descriptor: d.to_string(),
                    code: None,
                    exceptions: vec![],
                    signature: None,
                })
                .collect(),
            source_file: None,
            signature: None,
            inner_classes: vec![],
        }
    }

    #[test]
    fn fernflower_and_inheritance_and_jdk_overrides() {
        let base = dummy_class(
            "a",
            Some("java/applet/Applet"),
            vec!["java/lang/Runnable"],
            vec![("init", "()V"), ("run", "()V"), ("b", "(I)V")],
        );
        let sub = dummy_class("c", Some("a"), vec![], vec![("b", "(I)V")]);

        let classes = vec![base, sub];
        let resolver = NameResolver::build(&classes, &MappingSet::empty());

        assert_eq!(resolver.classes["a"].ts_name, "class_1");
        assert_eq!(resolver.classes["c"].ts_name, "class_2");
        assert_eq!(resolver.classes["a"].provenance, "obf: a");

        // JDK overrides keep exact name
        let init_m = &resolver.methods[&("a".into(), "init".into(), "()V".into())];
        assert_eq!(init_m.ts_name, "init");
        assert!(init_m.is_override);
        assert!(init_m.is_jdk_override);

        let run_m = &resolver.methods[&("a".into(), "run".into(), "()V".into())];
        assert_eq!(run_m.ts_name, "run");
        assert!(!run_m.is_override); // Runnable is interface, not superclass
        assert!(run_m.is_jdk_override);

        // Internal override shares Fernflower name and marks subclass override = true
        let base_b = &resolver.methods[&("a".into(), "b".into(), "(I)V".into())];
        let sub_b = &resolver.methods[&("c".into(), "b".into(), "(I)V".into())];
        assert_eq!(base_b.ts_name, sub_b.ts_name);
        assert!(!base_b.is_override);
        assert!(sub_b.is_override);
    }

    /// Build a mapping file from rows whose cells are separated by `|`.
    fn tsv(rows: &[&str]) -> String {
        let mut text = format!("{}\n", tsv::TSV_HEADER);
        for row in rows {
            text.push_str(&row.replace('|', "\t"));
            text.push('\n');
        }
        text
    }

    fn parse_error(rows: &[&str]) -> String {
        MappingSet::parse_tsv(&tsv(rows)).unwrap_err().to_string()
    }

    #[test]
    fn tsv_roundtrip_and_keyword_escaping() {
        let text = tsv(&[
            "class|a|||||Client|",
            "field|a|in|I|||default|",
            "method|a|b|(I)V|||draw|",
            "param|a|b|(I)V|1||x|",
        ]);
        let parsed = MappingSet::parse_tsv(&text).unwrap();
        assert_eq!(parsed.classes["a"].mapped_name, "Client");
        assert_eq!(
            parsed.classes["a"].fields[&("in".into(), "I".into())].mapped_name,
            "default"
        );
        let reparsed = MappingSet::parse_tsv(&parsed.to_tsv()).unwrap();
        let method = &reparsed.classes["a"].methods[&("b".into(), "(I)V".into())];
        assert_eq!(method.mapped_name, "draw");
        assert_eq!(method.params[&1], "x");
        assert_eq!(reparsed.to_tsv(), parsed.to_tsv());
        assert_eq!(sanitize_member_ident("default"), "default$");
        assert_eq!(sanitize_member_ident("in"), "in$");
    }

    #[test]
    fn tsv_locals_in_any_row_order() {
        // rows may come before the rows for the method and class that own them
        let text = tsv(&[
            "local|a|b|(I)V|2|14|count|",
            "local|a|b|(I)V|2|3|i|",
            "local|a|b|(I)V|3|20|obj|",
            "method|a|b|(I)V|||draw|",
            "class|a|||||Client|",
        ]);
        let parsed = MappingSet::parse_tsv(&text).unwrap();
        let mm = &parsed.classes["a"].methods[&("b".into(), "(I)V".into())];
        // slot 2 resolves to its earliest-starting variable
        assert_eq!(mm.locals[&2], "i");
        assert_eq!(mm.locals[&3], "obj");
        assert_eq!(mm.local_entries.len(), 3);

        let reparsed = MappingSet::parse_tsv(&parsed.to_tsv()).unwrap();
        let mm2 = &reparsed.classes["a"].methods[&("b".into(), "(I)V".into())];
        assert_eq!(mm2.local_entries, mm.local_entries);
        assert_eq!(mm2.locals, mm.locals);
    }

    #[test]
    fn tsv_comments_and_spreadsheet_saves() {
        // a byte order mark, CRLF line ends, dropped and extra trailing tabs, quotes in a comment
        let header = tsv::TSV_HEADER;
        let text = format!(
            "\u{feff}{header}\r\nclass\ta\t\t\t\t\tClient\ta \"b\"\\tc\\\\d\\ne\r\n\r\n\
             field\ta\tb\tI\t\t\tfirst\r\nfield\ta\tc\tI\t\t\tsecond\t\t\r\n"
        );
        let parsed = MappingSet::parse_tsv(&text).unwrap();
        let class = &parsed.classes["a"];
        assert_eq!(class.comment.as_deref(), Some("a \"b\"\tc\\d\ne"));
        assert_eq!(class.fields.len(), 2);
        assert_eq!(class.fields[&("b".into(), "I".into())].comment, None);
        let reparsed = MappingSet::parse_tsv(&parsed.to_tsv()).unwrap();
        assert_eq!(reparsed.classes["a"].comment, class.comment);
    }

    #[test]
    fn tsv_rejects_mistakes() {
        assert!(matches!(
            MappingSet::parse_tsv("tiny\t2\t0\tobf\tnamed\n"),
            Err(MappingError::InvalidHeader(_))
        ));
        assert!(matches!(
            MappingSet::parse_tsv(""),
            Err(MappingError::InvalidHeader(_))
        ));

        let class = "class|a|||||Client|";
        let method = "method|a|b|()V|||run|";
        assert!(parse_error(&["klass|a|||||Client|"]).contains("unknown kind"));
        assert!(parse_error(&["field|a|b|I|||x|"]).contains("no `class` row for a"));
        assert!(parse_error(&[class, "param|a|b|()V|1||x|"]).contains("no `method` row"));
        assert!(parse_error(&[class, method, "local|a|b|(I)V|1|2|x|"]).contains("no `method` row"));
        assert!(parse_error(&[class, class]).contains("line 3: class a is mapped twice"));
        assert!(parse_error(&[class, method, method]).contains("is mapped twice"));
        assert!(
            parse_error(&[
                class,
                method,
                "local|a|b|()V|1|2|x|",
                "local|a|b|()V|1|2|y|"
            ])
            .contains("is mapped twice")
        );
        assert!(parse_error(&[class, method, "local|a|b|()V|1||x|"]).contains("needs a `start`"));
        assert!(
            parse_error(&[class, method, "param|a|b|()V|one||x|"]).contains("not a valid number")
        );
        assert!(
            parse_error(&[class, method, "param|a|b|()V|1|2|x|"])
                .contains("must not have a `start`")
        );
        assert!(parse_error(&[class, method, "param|a|b|()V|1||x|note"]).contains("`comment`"));
        assert!(parse_error(&["class|a||||||"]).contains("needs a `name`"));
        assert!(parse_error(&["class|a|||||Client||extra"]).contains("too many columns"));
        assert!(
            parse_error(&[class, "field|a|b|I|||.bad|"]).contains("invalid qualified member name")
        );
    }

    #[test]
    fn tsv_relocates_members_via_qualified_name_or_target_column() {
        let qualified = format!(
            "{}\n\
             class\ta\t\t\t\t\tpkg/Alpha\t\n\
             field\ta\tf\tI\t\t\tpkg/Beta.count\t\n\
             method\ta\tm\t()V\t\t\tutil/MathOps.sin\t\n",
            tsv::TSV_HEADER
        );
        let parsed = MappingSet::parse_tsv(&qualified).unwrap();
        let fm = &parsed.classes["a"].fields[&("f".into(), "I".into())];
        assert_eq!(fm.mapped_name, "count");
        assert_eq!(fm.target_class.as_deref(), Some("pkg/Beta"));
        let mm = &parsed.classes["a"].methods[&("m".into(), "()V".into())];
        assert_eq!(mm.mapped_name, "sin");
        assert_eq!(mm.target_class.as_deref(), Some("util/MathOps"));
        // Round-trip preserves target_class in standard 8-column TSV
        let reparsed = MappingSet::parse_tsv(&parsed.to_tsv()).unwrap();
        assert_eq!(
            reparsed.classes["a"].fields[&("f".into(), "I".into())]
                .target_class
                .as_deref(),
            Some("pkg/Beta")
        );
        assert_eq!(
            reparsed.classes["a"].methods[&("m".into(), "()V".into())]
                .target_class
                .as_deref(),
            Some("util/MathOps")
        );

        // 9-column header with dedicated `target` column
        let nine_col = format!(
            "{}\n\
             class\ta\t\t\t\t\tpkg/Alpha\t\t\n\
             field\ta\tf\tI\t\t\tcount\t\tpkg/Beta\n\
             method\ta\tm\t()V\t\t\tsin\tnote\tutil/MathOps\n",
            tsv::TSV_HEADER_WITH_TARGET
        );
        let parsed9 = MappingSet::parse_tsv(&nine_col).unwrap();
        assert_eq!(
            parsed9.classes["a"].fields[&("f".into(), "I".into())]
                .target_class
                .as_deref(),
            Some("pkg/Beta")
        );
        assert_eq!(
            parsed9.classes["a"].methods[&("m".into(), "()V".into())]
                .target_class
                .as_deref(),
            Some("util/MathOps")
        );
        assert_eq!(
            parsed9.classes["a"].methods[&("m".into(), "()V".into())]
                .comment
                .as_deref(),
            Some("note")
        );
    }
}
