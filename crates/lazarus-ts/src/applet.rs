use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use lazarus_classfile::{ClassFile, ConstantPoolEntry, Instruction, MemberRef};
use lazarus_ir::{ClassHierarchy, IrExpr, IrMethod, deobfuscate_method, lift_method};
use lazarus_mapping::{AppletParam, MappingSet};

use crate::fields::{children, stmt_exprs, term_exprs};

pub(crate) type Parameters = BTreeMap<String, AppletParam>;

fn is_get_parameter(method: &MemberRef, hierarchy: &ClassHierarchy) -> bool {
    method.name == "getParameter"
        && method.descriptor == "(Ljava/lang/String;)Ljava/lang/String;"
        && (hierarchy.is_subclass(&method.owner, "java/applet/Applet")
            || method.owner == "java/applet/AppletStub")
}

fn collect_names(method: &IrMethod, hierarchy: &ClassHierarchy, names: &mut BTreeSet<String>) {
    fn visit(expr: &IrExpr, hierarchy: &ClassHierarchy, names: &mut BTreeSet<String>) {
        if let IrExpr::Invoke { method, args, .. } = expr
            && let [IrExpr::StringConst(name)] = args.as_slice()
            && is_get_parameter(method, hierarchy)
            && !name.is_empty()
            && !name.contains(['=', '\r', '\n'])
        {
            names.insert(name.clone());
        }
        for child in children(expr) {
            visit(child, hierarchy, names);
        }
    }
    for block in &method.blocks {
        for expr in block
            .stmts
            .iter()
            .flat_map(stmt_exprs)
            .chain(term_exprs(&block.terminator))
        {
            visit(expr, hierarchy, names);
        }
    }
}

fn resolve_parameters(
    names: BTreeSet<String>,
    mut mapped: Parameters,
    original: Option<&[u8]>,
) -> Parameters {
    let mut common = MappingSet::parse_tsv(include_str!("applet.tsv"))
        .expect("invalid bundled applet parameter table")
        .applet;
    for name in names {
        let starter = common.remove(&name).unwrap_or_default();
        mapped.entry(name).or_insert(starter);
    }
    if let Some(original) = original {
        // The launcher determines presence as well as values. Keep descriptions for absent names.
        for param in mapped.values_mut() {
            param.value = None;
        }
        let text = String::from_utf8_lossy(original);
        for line in text.trim_start_matches('\u{feff}').lines() {
            if let Some((name, value)) = line.strip_prefix("param=").and_then(|p| p.split_once('='))
                && !name.is_empty()
            {
                mapped
                    .entry(name.to_string())
                    .or_insert_with(|| common.remove(name).unwrap_or_default())
                    .value = Some(value.to_string());
            }
        }
    }
    mapped
}

pub(crate) fn from_ir(
    lifted: &[Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
    mapped: &Parameters,
    original: Option<&[u8]>,
) -> Parameters {
    let mut names = BTreeSet::new();
    for method in lifted.iter().flatten() {
        collect_names(method, hierarchy, &mut names);
    }
    resolve_parameters(names, mapped.clone(), original)
}

/// Discover applet rows for a new mapping without decompiling the whole client.
pub fn discover_applet_parameters(
    classes: &[ClassFile],
    original: Option<&[u8]>,
) -> crate::Result<BTreeMap<String, AppletParam>> {
    let hierarchy = ClassHierarchy::from_classes(classes);
    let internal = classes.iter().map(|cf| cf.this_class.clone()).collect();
    let mut names = BTreeSet::new();
    for cf in classes {
        let pool = &cf.constant_pool;
        if !pool
            .entries
            .iter()
            .any(|entry| matches!(entry, ConstantPoolEntry::Utf8(name) if name == "getParameter"))
        {
            continue;
        }
        for method in &cf.methods {
            let Some(code) = &method.code else { continue };
            if code.instructions.iter().any(|ins| {
                let index = match ins.op {
                    Instruction::InvokeVirtual(i)
                    | Instruction::InvokeSpecial(i)
                    | Instruction::InvokeInterface { index: i, .. } => i,
                    _ => return false,
                };
                pool.method_ref(index)
                    .is_ok_and(|method| is_get_parameter(&method, &hierarchy))
            }) {
                let mut ir = lift_method(cf, method, &internal, &hierarchy)?;
                deobfuscate_method(
                    &mut ir,
                    &Default::default(),
                    &Default::default(),
                    &Default::default(),
                    &hierarchy,
                );
                collect_names(&ir, &hierarchy, &mut names);
            }
        }
    }
    Ok(resolve_parameters(names, Parameters::new(), original))
}

/// Unset names remain comments so Applet.getParameter still returns Java null for them.
pub(crate) fn config(params: &Parameters) -> String {
    let mut text = String::new();
    for (name, param) in params {
        if let Some(value) = &param.value {
            let _ = writeln!(text, "param={name}={value}");
        } else {
            let _ = writeln!(text, "# param={name}=");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_uses_only_detected_names_and_explicit_rows() {
        let names = ["free", "lowmem", "nodeid", "portoff", "unknown"]
            .map(String::from)
            .into();
        let mapped = MappingSet::parse_tsv(concat!(
            "kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment\n",
            "applet\t\t\t\t\t\tlowmem\t\n",
            "applet\t\t\t\t\t\tnodeid=12\t\n",
            "applet\t\t\t\t\t\textra=\t\n",
        ))
        .unwrap();
        assert_eq!(
            config(&resolve_parameters(names, mapped.applet, None)),
            "param=extra=\nparam=free=0\n# param=lowmem=\nparam=nodeid=12\nparam=portoff=0\n# param=unknown=\n"
        );
        assert!(
            config(&resolve_parameters(
                BTreeSet::new(),
                Parameters::new(),
                None
            ))
            .is_empty()
        );
    }

    #[test]
    fn launcher_supplies_dynamic_keys_and_preserves_absence() {
        let names = ["lowmem", "nodeid"].map(String::from).into();
        let original = "\u{feff}param=nodeid=7\r\ncodebase=example\r\nparam=dynamic=\r\nparam=nodeid=14\r\nparam=token=a=b\r\n";
        let params = resolve_parameters(names, Parameters::new(), Some(original.as_bytes()));
        assert_eq!(params["nodeid"].value.as_deref(), Some("14"));
        assert_eq!(params["lowmem"].value, None);
        assert_eq!(params["dynamic"].value.as_deref(), Some(""));
        assert_eq!(params["token"].value.as_deref(), Some("a=b"));
        assert_eq!(params.len(), 4);
    }
}
