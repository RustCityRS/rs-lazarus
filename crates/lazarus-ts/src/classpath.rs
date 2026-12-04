use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use lazarus_classfile::{ClassFile, ConstantPoolEntry};

use crate::{Result, quote_ts_string, vendor};

/// The names available to Java reflection, including JAR classes with no emitted members.
/// Install the names before evaluating client classes: a Java static initializer can call
/// ClassLoader.loadClass before the generated constructor and field tables are available.
pub(super) fn write(src: &Path, input: &[ClassFile], runtime: Option<&str>) -> Result<bool> {
    let path = src.join("$classpath.ts");
    if !input.iter().any(uses_name_lookup) {
        let _ = fs::remove_file(path);
        return Ok(false);
    }
    let mut names: BTreeSet<String> = input
        .iter()
        .map(|class| class.this_class.replace('/', "."))
        .collect();
    // The runtime represents these two classes directly as JavaScript values.
    names.extend(["java.lang.Object".to_owned(), "java.lang.String".to_owned()]);
    if let Some(dir) = vendor::locate_runtime_dir(runtime) {
        let root = dir.join("src");
        for package in ["java", "javax", "sun", "com"] {
            let dir = root.join(package);
            if dir.is_dir() {
                collect_runtime_classes(&root, &dir, &mut names)?;
            }
        }
    }
    let entries = names
        .iter()
        .map(|name| quote_ts_string(name))
        .collect::<Vec<_>>()
        .join(",\n    ");
    fs::write(
        path,
        format!(
            "import {{ Class }} from './std/java/lang/Class';\n\nClass.installClassPath([\n    {entries}\n]);\n"
        ),
    )?;
    Ok(true)
}

fn uses_name_lookup(class: &ClassFile) -> bool {
    let pool = &class.constant_pool;
    pool.entries.iter().enumerate().any(|(index, entry)| {
        matches!(entry, ConstantPoolEntry::Methodref { .. })
            && pool.method_ref(index as u16).is_ok_and(|method| {
                (method.owner == "java/lang/Class" && method.name == "forName")
                    // javac can reference the inherited method through a ClassLoader subclass.
                    || (method.name == "loadClass"
                        && matches!(method.descriptor.as_str(),
                            "(Ljava/lang/String;)Ljava/lang/Class;" | "(Ljava/lang/String;Z)Ljava/lang/Class;"))
            })
    })
}

/// A runtime Java class or interface lives in the module bearing its name. Skip supporting
/// modules such as java.nio.BufferBytes that expose utility functions rather than a Java type.
fn collect_runtime_classes(root: &Path, dir: &Path, names: &mut BTreeSet<String>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_runtime_classes(root, &path, names)?;
            continue;
        }
        if path.extension().is_none_or(|ext| ext != "ts") {
            continue;
        }
        let stem = path.file_stem().unwrap().to_string_lossy();
        let source = fs::read_to_string(&path)?;
        if !source.lines().any(|line| {
            let mut words = line
                .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '$'))
                .filter(|part| !part.is_empty())
                .skip_while(|part| matches!(*part, "export" | "default" | "abstract" | "declare"));
            matches!(words.next(), Some("class" | "interface" | "type"))
                && words.next() == Some(stem.as_ref())
        }) {
            continue;
        }
        let relative = path.strip_prefix(root).unwrap().with_extension("");
        let name = relative
            .iter()
            .map(|s| s.to_string_lossy())
            .collect::<Vec<_>>()
            .join(".");
        // The Java and javax nested types are vendored with '_' in their module names.
        let binary = if name.starts_with("java.") || name.starts_with("javax.") {
            name.replace('_', "$")
        } else {
            name
        };
        names.insert(binary);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn includes_java_binary_names_for_runtime_classes_and_type_only_shims() {
        let root = vendor::locate_runtime_dir(None).unwrap().join("src");
        let mut names = BTreeSet::new();
        for package in ["java", "javax", "sun", "com"] {
            collect_runtime_classes(&root, &root.join(package), &mut names).unwrap();
        }
        for name in [
            "java.lang.CharSequence",
            "java.lang.Runtime",
            "java.nio.ByteBuffer",
            "java.util.Map$Entry",
            "javax.media.opengl.GLDrawable",
            "javax.sound.sampled.DataLine$Info",
            "sun.misc.Unsafe",
            "com.sun.opengl.impl.glu.mipmap.Type_Widget",
        ] {
            assert!(names.contains(name), "{name}");
        }
        assert!(!names.contains("java.nio.BufferBytes"));
        assert!(!names.contains("java.util.MapView"));
    }
}
