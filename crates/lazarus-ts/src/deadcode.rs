//! Methods the obfuscator left behind uncalled.
//!
//! Later clients' obfuscator (742) keeps the original of most methods beside the copy it gives a
//! dummy parameter, and only the copies are called: more than half of the jar's methods are dead
//! code. They are left out before anything else looks at the classes, so they are neither
//! decompiled, nor counted by the field, async or empty-class analyses, nor in need of names.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use lazarus_classfile::{ClassFile, ConstantPoolEntry, Instruction};
use lazarus_mapping::MappingSet;

/// Short JDK method names a client method can override although they look obfuscated.
const JDK_SHORT_NAMES: &[&str] = &["run", "get", "put", "add", "set", "end"];

/// A name the obfuscator gave: one to three letters (the later clients use three).
fn is_obfuscated_name(name: &str) -> bool {
    (1..=3).contains(&name.len())
        && name.bytes().all(|b| b.is_ascii_alphabetic())
        && !JDK_SHORT_NAMES.contains(&name)
}

type MethodKey = (String, String, String);

/// Removes every method with an obfuscated name that no call can reach, until none is left (a
/// method only dead code calls is dead too), and returns how many went. A call reaches the
/// method of its class or an ancestor that it resolves to and every override in a descendant.
/// Kept regardless: constructors and static initialisers, natives, every method of a class that
/// declares natives (native code calls back into those classes) and their overrides, names looked
/// up reflectively, and the mapping's `jni` members.
pub(crate) fn drop_uncalled_methods(classes: &mut [ClassFile], mappings: &MappingSet) -> usize {
    let native_classes: BTreeSet<String> = classes
        .iter()
        .filter(|cf| cf.methods.iter().any(|m| m.access_flags.is_native()))
        .map(|cf| cf.this_class.clone())
        .collect();
    let reflected = crate::collect_reflect_method_names(classes);
    let jni: BTreeSet<MethodKey> = mappings
        .classes
        .iter()
        .flat_map(|(class, cm)| {
            cm.jni
                .keys()
                .map(move |(member, desc)| (class.clone(), member.clone(), desc.clone()))
        })
        .collect();

    // supertypes (superclass and interfaces) and subtypes within the jar
    let parents: BTreeMap<String, Vec<String>> = classes
        .iter()
        .map(|cf| {
            let mut p: Vec<String> = cf.super_class.iter().cloned().collect();
            p.extend(cf.interfaces.iter().cloned());
            (cf.this_class.clone(), p)
        })
        .collect();
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (c, ps) in &parents {
        for p in ps {
            children.entry(p.clone()).or_default().push(c.clone());
        }
    }
    let related = |start: &str, edges: &BTreeMap<String, Vec<String>>| -> Vec<String> {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut stack = vec![start.to_string()];
        while let Some(c) = stack.pop() {
            if !seen.insert(c.clone()) {
                continue;
            }
            if let Some(next) = edges.get(&c) {
                stack.extend(next.iter().cloned());
            }
        }
        seen.into_iter().collect()
    };
    // What a call through a class can reach: the class and its ancestors, every descendant, and
    // the ancestors of those (a subclass can implement an interface method with one it inherits).
    let ancestors: BTreeMap<String, Vec<String>> = parents
        .keys()
        .map(|c| (c.clone(), related(c, &parents)))
        .collect();
    let mut family: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in parents.keys() {
        let mut f: BTreeSet<String> = BTreeSet::new();
        for d in related(c, &children) {
            match ancestors.get(&d) {
                Some(a) => f.extend(a.iter().cloned()),
                None => {
                    f.insert(d);
                }
            }
        }
        family.insert(c.clone(), f.into_iter().collect());
    }

    let mut dropped = 0;
    loop {
        let declared: HashSet<MethodKey> = classes
            .iter()
            .flat_map(|cf| {
                cf.methods
                    .iter()
                    .map(|m| (cf.this_class.clone(), m.name.clone(), m.descriptor.clone()))
            })
            .collect();
        let mut called: HashSet<MethodKey> = HashSet::new();
        let reach = |owner: &str, name: &str, desc: &str, called: &mut HashSet<MethodKey>| {
            let Some(f) = family.get(owner) else { return };
            for c in f {
                let key = (c.clone(), name.to_string(), desc.to_string());
                if declared.contains(&key) {
                    called.insert(key);
                }
            }
        };
        for cf in classes.iter() {
            // a native class's methods may be called from native code: their overrides stay
            if native_classes.contains(&cf.this_class) {
                for m in &cf.methods {
                    reach(&cf.this_class, &m.name, &m.descriptor, &mut called);
                }
            }
            for m in &cf.methods {
                let Some(code) = &m.code else { continue };
                for ins in &code.instructions {
                    let index = match ins.op {
                        Instruction::InvokeVirtual(i)
                        | Instruction::InvokeSpecial(i)
                        | Instruction::InvokeStatic(i)
                        | Instruction::InvokeInterface { index: i, .. } => i,
                        _ => continue,
                    };
                    if let Ok(r) = cf.constant_pool.method_ref(index) {
                        reach(&r.owner, &r.name, &r.descriptor, &mut called);
                    }
                }
            }
        }
        // A method that stays (a native class's, an interface's implemented by a native class, a
        // real name...) can be dispatched to its overrides in every related class: those stay too.
        let mut queue: Vec<MethodKey> = declared
            .iter()
            .filter(|(c, n, d)| {
                native_classes.contains(c)
                    || !is_obfuscated_name(n)
                    || reflected.contains(n)
                    || jni.contains(&(c.clone(), n.clone(), d.clone()))
            })
            .cloned()
            .chain(called.iter().cloned())
            .collect();
        let mut spread: HashSet<MethodKey> = HashSet::new();
        while let Some(key) = queue.pop() {
            if !spread.insert(key.clone()) {
                continue;
            }
            let mut reached = HashSet::new();
            reach(&key.0, &key.1, &key.2, &mut reached);
            for k in reached {
                if called.insert(k.clone()) {
                    queue.push(k);
                }
            }
        }
        let mut removed = 0;
        for cf in classes.iter_mut() {
            if native_classes.contains(&cf.this_class) {
                continue;
            }
            let class = cf.this_class.clone();
            let before = cf.methods.len();
            cf.methods.retain(|m| {
                let key = (class.clone(), m.name.clone(), m.descriptor.clone());
                m.name == "<init>"
                    || m.name == "<clinit>"
                    || m.access_flags.is_native()
                    || !is_obfuscated_name(&m.name)
                    || reflected.contains(&m.name)
                    || jni.contains(&key)
                    || called.contains(&key)
            });
            removed += before - cf.methods.len();
        }
        if removed == 0 {
            return dropped;
        }
        dropped += removed;
    }
}

/// The class names a class refers to: its class entries (supertypes, `new`, casts, catches,
/// member owners), the descriptors it uses or declares, and string constants that name a class
/// (as `Class.forName` would). Member names do not count: `bz` can also be a method's name.
fn referenced_classes(cf: &ClassFile, names: &BTreeSet<String>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut note = |name: &str| {
        if name != cf.this_class && names.contains(name) {
            out.insert(name.to_string());
        }
    };
    let mut descriptors: Vec<&str> = Vec::new();
    let pool = &cf.constant_pool;
    for entry in &pool.entries {
        match entry {
            ConstantPoolEntry::Class { name_index } => {
                if let Ok(name) = pool.utf8(*name_index) {
                    note(name);
                    descriptors.push(name); // `[Lname;`
                }
            }
            ConstantPoolEntry::String { string_index } => {
                if let Ok(text) = pool.utf8(*string_index) {
                    note(text);
                    note(&text.replace('.', "/"));
                }
            }
            ConstantPoolEntry::NameAndType {
                descriptor_index, ..
            } => {
                if let Ok(desc) = pool.utf8(*descriptor_index) {
                    descriptors.push(desc);
                }
            }
            _ => {}
        }
    }
    descriptors.extend(cf.fields.iter().map(|f| f.descriptor.as_str()));
    descriptors.extend(cf.methods.iter().map(|m| m.descriptor.as_str()));
    for desc in descriptors {
        let mut rest = desc;
        while let Some(start) = rest.find('L') {
            rest = &rest[start + 1..];
            let Some(end) = rest.find(';') else { break };
            note(&rest[..end]);
            rest = &rest[end + 1..];
        }
    }
    for parent in cf.super_class.iter().chain(&cf.interfaces) {
        note(parent);
    }
    out
}

/// Leaves out the decoy copies the obfuscator adds from 708 on: a class that keeps another
/// class's `SourceFile` (`bz` is "Compiled from mba.java", with `mba`'s fields) and that nothing
/// else refers to. Its code reads and writes the original's fields through `this`, which the
/// verifier rejects, so the JVM never loads it; decompiled, it does not type-check. A copy that a
/// kept class refers to stays, and so does any class kept only because a kept copy refers to it.
/// Returns how many went.
pub(crate) fn drop_decoy_classes(classes: &mut Vec<ClassFile>) -> usize {
    let names: BTreeSet<String> = classes.iter().map(|cf| cf.this_class.clone()).collect();
    let copies: BTreeSet<String> = classes
        .iter()
        .filter(|cf| {
            let Some(source) = cf
                .source_file
                .as_deref()
                .and_then(|s| s.strip_suffix(".java"))
            else {
                return false;
            };
            let (package, simple) = match cf.this_class.rsplit_once('/') {
                Some((package, simple)) => (format!("{package}/"), simple),
                None => (String::new(), cf.this_class.as_str()),
            };
            source != simple && names.contains(&format!("{package}{source}"))
        })
        .map(|cf| cf.this_class.clone())
        .collect();
    if copies.is_empty() {
        return 0;
    }
    let refs: BTreeMap<String, BTreeSet<String>> = classes
        .iter()
        .map(|cf| (cf.this_class.clone(), referenced_classes(cf, &names)))
        .collect();
    let mut kept: BTreeSet<String> = names.difference(&copies).cloned().collect();
    let mut work: Vec<String> = kept.iter().cloned().collect();
    while let Some(c) = work.pop() {
        for r in &refs[&c] {
            if kept.insert(r.clone()) {
                work.push(r.clone());
            }
        }
    }
    let before = classes.len();
    classes.retain(|cf| kept.contains(&cf.this_class));
    before - classes.len()
}

#[cfg(test)]
mod tests {
    use super::is_obfuscated_name;

    #[test]
    fn obfuscated_names_are_short_letters_only() {
        assert!(is_obfuscated_name("a"));
        assert!(is_obfuscated_name("akl"));
        assert!(!is_obfuscated_name("run"));
        assert!(!is_obfuscated_name("init"));
        assert!(!is_obfuscated_name("<init>"));
        assert!(!is_obfuscated_name("a1"));
    }
}
