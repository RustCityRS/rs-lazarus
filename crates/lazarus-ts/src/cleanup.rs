//! Keeps dead and empty files out of a generated project.
//!
//! * A class with nothing left in it (typically a holder whose statics have all moved away) that
//!   nothing refers to is not written.
//! * Class files that an earlier run generated and this one does not (renamed, moved or emptied
//!   classes) are deleted. Only files carrying the generator's own class header are touched, so
//!   anything written by hand stays.

use std::collections::BTreeSet;
use std::path::Path;

use lazarus_mapping::ResolvedClass;

use crate::jdk_map::ImportCollector;

/// Is the emitted class empty or purely a trivial no-op default constructor
/// (`constructor() {}` / `constructor() { super(); }`)?
fn is_noop_class(body: &str) -> bool {
    let code: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect();
    match code.as_slice() {
        [open, "}"] if open.starts_with("export ") && open.ends_with('{') => true,
        [open, "constructor() {", "}", "}"]
        | [open, "constructor() {", "super();", "}", "}"]
        | [open, "constructor() {}", "}"]
            if open.starts_with("export ") && open.ends_with('{') =>
        {
            true
        }
        _ => false,
    }
}

/// The empty or no-op classes that can be left out. Classes in `roots` (entry applet, reflectively
/// instantiated `Class.forName` targets, boot-wired classes) are always kept, as is any class that
/// a surviving class refers to (e.g. `new X()`, `extends X`, or type annotations). A chain of
/// no-op classes that only refer to each other goes as a whole.
pub(crate) fn dead_classes(
    emitted: &[(&str, &ResolvedClass, ImportCollector, String)],
    roots: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut dead: BTreeSet<String> = emitted
        .iter()
        .filter(|(obf, _, _, body)| !roots.contains(*obf) && is_noop_class(body))
        .map(|(obf, ..)| obf.to_string())
        .collect();
    loop {
        let needed: Vec<String> = emitted
            .iter()
            .filter(|(obf, ..)| !dead.contains(*obf))
            .flat_map(|(_, _, imports, _)| {
                imports
                    .internal_values
                    .iter()
                    .chain(&imports.internal_types)
            })
            .filter(|name| dead.contains(*name))
            .cloned()
            .collect();
        if needed.is_empty() {
            return dead;
        }
        for name in needed {
            dead.remove(&name);
        }
    }
}

/// Does the file carry the header the emitter writes above every class it generates?
fn is_generated_class(text: &str) -> bool {
    const ORIGINS: [&str; 3] = [
        "mapped synthetic class",
        "clustered scattered statics",
        "unscrambled scattered statics",
    ];
    let is_header = |line: &str| {
        let Some(comment) = line.strip_prefix("// ") else {
            return false;
        };
        // an optional revision label comes first: `// 530 obf: ab`
        let rest = comment.split_once(' ').map_or("", |(_, rest)| rest);
        [comment, rest].iter().any(|candidate| {
            ORIGINS.contains(candidate)
                || candidate
                    .strip_prefix("obf: ")
                    .is_some_and(|name| !name.is_empty() && !name.contains(' '))
        })
    };
    let lines: Vec<&str> = text.lines().collect();
    lines.windows(2).any(|pair| {
        is_header(pair[0])
            && pair[1].starts_with("export ")
            && (pair[1].contains("class ") || pair[1].contains("interface "))
    })
}

/// Deletes the generated class files below `src_dir` that are not in `keep` (paths relative to
/// `src_dir`, with `/`), then the folders this leaves empty. `std/` is left to the vendoring step.
/// Returns the number of files deleted.
///
/// Call this before writing: on a case-insensitive file system, a class whose name only changed
/// case would otherwise keep the old spelling.
pub(crate) fn remove_stale_files(
    src_dir: &Path,
    keep: &BTreeSet<String>,
) -> std::io::Result<usize> {
    fn visit(dir: &Path, prefix: &str, keep: &BTreeSet<String>) -> std::io::Result<usize> {
        let mut removed = 0;
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let relative = format!("{prefix}{name}");
            // `file_type` does not follow links, so nothing outside `src_dir` is ever visited
            let kind = entry.file_type()?;
            if kind.is_dir() {
                if relative == "std" {
                    continue;
                }
                let below = visit(&entry.path(), &format!("{relative}/"), keep)?;
                if below > 0 && std::fs::read_dir(entry.path())?.next().is_none() {
                    std::fs::remove_dir(entry.path())?;
                }
                removed += below;
            } else if kind.is_file()
                && name.ends_with(".ts")
                && !keep.contains(&relative)
                && std::fs::read_to_string(entry.path()).is_ok_and(|t| is_generated_class(&t))
            {
                std::fs::remove_file(entry.path())?;
                removed += 1;
            }
        }
        Ok(removed)
    }
    if !src_dir.is_dir() {
        return Ok(0);
    }
    visit(src_dir, "", keep)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_class_without_any_member_is_empty() {
        assert!(is_noop_class(
            "// 530 obf: fk\nexport class Statics_fk {\n}\n"
        ));
        assert!(is_noop_class(
            "// 530 obf: ah\nexport class Statics_ah extends Statics_wd {\n\n}\n"
        ));
        assert!(is_noop_class(
            "// 530 obf: oe\nexport class Statics_oe extends Canvas {\n\n    constructor() {\n        super();\n    }\n}\n"
        ));
        assert!(is_noop_class(
            "// 530 obf: x\nexport class X {\n    constructor() {\n    }\n}\n"
        ));
        assert!(!is_noop_class(
            "export class A {\n    static {\n        f();\n    }\n}\n"
        ));
        assert!(!is_noop_class(
            "export class Statics_cm {\n    constructor() {\n        new ParticleBase();\n    }\n}\n"
        ));
        assert!(!is_noop_class("export class A {\n    x: number = 0;\n}\n"));
        assert!(!is_noop_class(
            "let $clinitDone: boolean = false;\n\nexport class A {\n}\n"
        ));
    }

    #[test]
    fn recognises_only_generated_class_files() {
        for text in [
            "// 530 obf: fk\nexport class Statics_fk {\n}\n",
            "import { A } from '../$internal';\n\n// obf: ab\nexport abstract class B {\n}\n",
            "// 530 mapped synthetic class\nexport class LocalisedText {\n}\n",
            "// 530 clustered scattered statics\nexport class StaticGroup_1 {\n}\n",
        ] {
            assert!(is_generated_class(text), "{text}");
        }
        for text in [
            "export class Mine {\n}\n",
            "// notes about obf: names\nexport class Mine {\n}\n",
            "export class Mine {\n    // 530 obf: ab.c:I\n    static c = 0;\n}\n",
            "export * from './$internal';\n",
        ] {
            assert!(!is_generated_class(text), "{text}");
        }
    }

    #[test]
    fn removes_stale_generated_files_and_nothing_else() {
        let root = std::env::temp_dir().join(format!("lazarus-cleanup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: &str| {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, text).unwrap();
        };
        let generated = "// 530 obf: a\nexport class A {\n}\n";
        write("jagex3/old/A.ts", generated);
        write("jagex4/Kept.ts", generated);
        write("jagex4/notes.ts", "export const mine = 1;\n");
        write("jagex4/data.json", "{}");
        write("std/B.ts", generated);

        let keep = BTreeSet::from(["jagex4/Kept.ts".to_string()]);
        assert_eq!(remove_stale_files(&root, &keep).unwrap(), 1);

        assert!(!root.join("jagex3").exists(), "emptied folders go too");
        for path in [
            "jagex4/Kept.ts",
            "jagex4/notes.ts",
            "jagex4/data.json",
            "std/B.ts",
        ] {
            assert!(root.join(path).exists(), "{path}");
        }
        std::fs::remove_dir_all(&root).unwrap();
    }
}
