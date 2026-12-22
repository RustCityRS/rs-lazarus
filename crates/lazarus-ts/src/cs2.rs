use std::collections::{BTreeMap, BTreeSet};

use lazarus_ir::{ArrayElemType, IrExpr, IrMethod, IrStmt, IrTerminator};
use lazarus_mapping::{Cs2Opcode, MappingSet};

use crate::{EmitError, Result};

/// Run immediately after lifting, before small arrays become literals and before
/// dummy arguments disappear from the original method descriptors.
pub(crate) fn remap(classes: &mut [Vec<IrMethod>], mappings: &MappingSet) -> Result<()> {
    for ((owner, name, desc), rows) in &mappings.cs2 {
        let error = |reason| EmitError::Cs2 {
            method: format!("{owner}.{name}{desc}"),
            reason,
        };
        let method = classes
            .iter_mut()
            .flatten()
            .find(|m| m.class_name == *owner && m.method_name == *name && m.descriptor == *desc)
            .ok_or_else(|| error("lookup method not found".into()))?;
        remap_table(method, rows).map_err(error)?;
    }
    Ok(())
}

fn remap_table(
    method: &mut IrMethod,
    rows: &BTreeMap<u16, Cs2Opcode>,
) -> std::result::Result<(), String> {
    // A single return of new Command[] { Command.A, Command.B, ... }. A
    // surrounding exception handler is fine. Never rewrite arbitrary stores.
    let mut returns = method
        .blocks
        .iter_mut()
        .filter(|b| matches!(b.terminator, IrTerminator::Return(_)));
    let Some(block) = returns.next().filter(|_| returns.next().is_none()) else {
        return Err("expected a single return of the opcode array".into());
    };
    let (
        [
            IrStmt::AssignTemp {
                id,
                value:
                    IrExpr::NewArray {
                        elem: ArrayElemType::Ref(element),
                        length,
                    },
                ..
            },
            stores @ ..,
        ],
        IrTerminator::Return(Some(IrExpr::Temp(result, _))),
    ) = (block.stmts.as_mut_slice(), &block.terminator)
    else {
        return Err("expected a literal array of opcode fields".into());
    };
    let IrExpr::IntConst(len @ 1..=65536) = **length else {
        return Err("expected a constant array length between 1 and 65536".into());
    };
    if *id != *result || !method.descriptor.ends_with(&format!(")[L{element};")) {
        return Err("method must return the initialized opcode array".into());
    }

    let mut indices = BTreeMap::new();
    let descriptor = format!("L{element};");
    for store in stores {
        let IrStmt::ArrayStore {
            array: IrExpr::Temp(array, _),
            index: IrExpr::IntConst(index),
            value: IrExpr::GetStatic { field, .. },
            ..
        } = store
        else {
            return Err("expected constant indices and static opcode fields".into());
        };
        if array != id || field.descriptor != descriptor || !(0..len).contains(index) {
            return Err(format!("invalid opcode array store at index {index}"));
        }
        let source = *index as u16;
        if indices.insert(source, index).is_some() {
            return Err(format!("opcode {source} initialized twice"));
        }
    }

    // Validate the complete permutation before changing anything. Unmentioned
    // opcodes keep their slots and must be included when checking collisions.
    for &source in rows.keys() {
        if !indices.contains_key(&source) {
            return Err(format!(
                "source opcode {source} is missing from the lookup table"
            ));
        }
    }
    let mut destinations = BTreeSet::new();
    for &source in indices.keys() {
        let target = rows.get(&source).map_or(source, |row| row.opcode);
        if i32::from(target) >= len {
            return Err(format!(
                "target opcode {target} outside array of length {len}"
            ));
        }
        if !destinations.insert(target) {
            return Err(format!("multiple commands map to opcode {target}"));
        }
    }
    for (source, index) in indices {
        if let Some(row) = rows.get(&source) {
            *index = i32::from(row.opcode);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::load_archive;
    use lazarus_ir::{ClassHierarchy, lift_method};
    use lazarus_mapping::tsv::TSV_HEADER;
    use std::{path::Path, sync::LazyLock};

    static LOOKUP: LazyLock<IrMethod> = LazyLock::new(|| {
        let jar = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/rs3/858/client.jar");
        let archive = load_archive(jar).unwrap();
        let hierarchy = ClassHierarchy::from_classes(&archive.classes);
        let names = archive
            .classes
            .iter()
            .map(|c| c.this_class.clone())
            .collect();
        let owner = archive
            .classes
            .iter()
            .find(|c| c.this_class == "wc")
            .unwrap();
        let method = owner
            .methods
            .iter()
            .find(|m| m.name == "n" && m.descriptor == "(I)[Lrc;")
            .unwrap();
        lift_method(owner, method, &names, &hierarchy).unwrap()
    });

    fn mapping(rows: &str) -> MappingSet {
        MappingSet::parse_tsv(&format!("{TSV_HEADER}\n{rows}")).unwrap()
    }

    #[test]
    fn relinks_the_lookup_without_changing_commands_or_unmapped_indices() {
        let mut methods = [vec![LOOKUP.clone()]];
        remap(&mut methods, &MappingSet::empty()).unwrap();
        assert_eq!(methods[0][0], *LOOKUP);
        let rows = mapping(
            "cs2\twc\tn\t(I)[Lrc;\t316\t\t255\treturn\n\
                            cs2\twc\tn\t(I)[Lrc;\t255\t\t316\t",
        );
        remap(&mut methods, &rows).unwrap();
        let mut expected = LOOKUP.clone();
        let mut swapped = 0;
        for stmt in expected.blocks.iter_mut().flat_map(|b| &mut b.stmts) {
            if let IrStmt::ArrayStore {
                index: IrExpr::IntConst(index @ (316 | 255)),
                ..
            } = stmt
            {
                *index = if *index == 316 { 255 } else { 316 };
                swapped += 1;
            }
        }
        assert_eq!(swapped, 2);
        assert_eq!(methods[0][0], expected);
    }

    #[test]
    fn rejects_stale_opcodes_and_collisions_with_unmapped_commands() {
        for (row, problem) in [
            ("cs2\twc\tmissing\t(I)[Lrc;\t316\t\t255", "method not found"),
            ("cs2\twc\tn\t(I)[Lrc;\t1224\t\t0", "source opcode 1224"),
            ("cs2\twc\tn\t(I)[Lrc;\t0\t\t1224", "target opcode 1224"),
            ("cs2\twc\tn\t(I)[Lrc;\t316\t\t255", "multiple commands"),
        ] {
            let mut methods = [vec![LOOKUP.clone()]];
            let error = remap(&mut methods, &mapping(row)).unwrap_err().to_string();
            assert!(error.contains(problem), "{error}");
            assert_eq!(methods[0][0], *LOOKUP);
        }
    }
}
