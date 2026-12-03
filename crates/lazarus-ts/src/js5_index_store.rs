//! Some JS5 clients open the data and archive-index files, yet pass an uninitialized store to
//! every archive provider. Connect those files using the client's own sector-store constructor.

use lazarus_classfile::MemberRef;
use lazarus_ir::{IrExpr, IrMethod, IrStmt, IrType, temps::visit_exprs_pub};

/// A buffered file assigned directly from opening the named Java cache file.
fn opened_file<'a>(stmts: &'a [IrStmt], name: &str) -> Option<(usize, &'a MemberRef)> {
    let mut matches = stmts.iter().enumerate().filter_map(|(at, stmt)| {
        let IrStmt::PutStatic {
            field,
            value: value @ IrExpr::NewObject { .. },
        } = stmt
        else {
            return None;
        };
        let mut found = false;
        visit_exprs_pub(value, &mut |e| {
            found |= matches!(e, IrExpr::StringConst(s) if s == name);
        });
        found.then_some((at, field))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// JS5 opens both files in one straight-line block. Either assignment can come first.
fn cache_files(stmts: &[IrStmt]) -> Option<(usize, &MemberRef, &MemberRef)> {
    let (a, data) = opened_file(stmts, "main_file_cache.dat2")?;
    let (b, index) = opened_file(stmts, "main_file_cache.idx255")?;
    (data != index && data.descriptor == index.descriptor).then_some((a.max(b), data, index))
}

/// Match the provider factory's data flow: store(id, data, indexes[id], limit), followed by
/// providers[id] = provider(id, thatStore, sharedIndexStore, ...). Derive the archive-255
/// constructor from the same call, including the client's entry size limit and buffer types.
fn provider_stores(
    method: &IrMethod,
    data: &MemberRef,
    index: &MemberRef,
) -> Vec<(MemberRef, IrExpr)> {
    let mut stores = Vec::new();
    let stmts = || method.blocks.iter().flat_map(|b| &b.stmts);
    for stmt in stmts() {
        let IrStmt::AssignLocal {
            dst,
            value:
                IrExpr::NewObject {
                    class,
                    ctor_desc,
                    args,
                },
        } = stmt
        else {
            continue;
        };
        let [
            id,
            data_arg @ IrExpr::GetStatic { field, ty },
            IrExpr::ArrayLoad {
                array,
                index: group,
                ..
            },
            limit @ IrExpr::IntConst(max),
        ] = args.as_slice()
        else {
            continue;
        };
        if field != data
            || id != group.as_ref()
            || *max <= 0
            || !matches!(array.as_ref(), IrExpr::GetStatic { field, .. } if field.descriptor.strip_prefix('[') == Some(data.descriptor.as_str()))
            || ctor_desc != &format!("(I{}{}I)V", data.descriptor, index.descriptor)
        {
            continue;
        }
        for call in stmts() {
            let IrStmt::ArrayStore {
                index: provider_id,
                value: IrExpr::Invoke { args, .. },
                ..
            } = call
            else {
                continue;
            };
            let [
                archive,
                IrExpr::Local(store, IrType::Ref(store_type)),
                IrExpr::GetStatic {
                    field: shared,
                    ty: IrType::Ref(shared_type),
                },
                ..,
            ] = args.as_slice()
            else {
                continue;
            };
            if store == dst
                && class == store_type
                && class == shared_type
                && provider_id == id
                && archive == id
            {
                stores.push((
                    shared.clone(),
                    IrExpr::NewObject {
                        class: class.clone(),
                        ctor_desc: ctor_desc.clone(),
                        args: vec![
                            IrExpr::IntConst(255),
                            data_arg.clone(),
                            IrExpr::GetStatic {
                                field: index.clone(),
                                ty: ty.clone(),
                            },
                            limit.clone(),
                        ],
                    },
                ));
            }
        }
    }
    stores
}

/// Repair only a uniquely identified, unwritten JS5 store. Lifting has already resolved
/// inherited static field references, so a writer through a subclass is also respected.
pub(crate) fn connect(methods: &mut [Vec<IrMethod>]) -> bool {
    let mut openings = methods
        .iter()
        .flatten()
        .flat_map(|m| &m.blocks)
        .filter_map(|b| cache_files(&b.stmts));
    let Some((_, data, index)) = openings.next() else {
        return false;
    };
    if openings.any(|(_, d, i)| (d, i) != (data, index)) {
        return false;
    }
    let mut factories = methods
        .iter()
        .flatten()
        .flat_map(|m| provider_stores(m, data, index));
    let Some((store, value)) = factories.next() else {
        return false;
    };
    if factories.any(|(s, v)| s != store || v != value) {
        return false;
    }
    if methods
        .iter()
        .flatten()
        .flat_map(|m| &m.blocks)
        .flat_map(|b| &b.stmts)
        .any(|s| matches!(s, IrStmt::PutStatic { field, .. } if field == &store))
    {
        return false;
    }
    for block in methods.iter_mut().flatten().flat_map(|m| &mut m.blocks) {
        if let Some((at, ..)) = cache_files(&block.stmts) {
            block.stmts.insert(
                at + 1,
                IrStmt::PutStatic {
                    field: store.clone(),
                    value: value.clone(),
                },
            );
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::load_archive;
    use lazarus_ir::{ClassHierarchy, deobfuscate_method, lift_method};
    use std::path::Path;

    /// The 742 GameShell and JS5 archive factory as shipped, before static fields are relocated.
    fn cache_methods() -> Vec<Vec<IrMethod>> {
        let jar = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/rs2/742/client.jar");
        let archive = load_archive(jar).unwrap();
        let hierarchy = ClassHierarchy::from_classes(&archive.classes);
        let names = archive
            .classes
            .iter()
            .map(|c| c.this_class.clone())
            .collect();
        let mut methods = Vec::new();
        for class in &archive.classes {
            for m in &class.methods {
                if !(class.this_class == "ch" && m.name == "el"
                    || class.this_class == "nh"
                        && m.name == "k"
                        && m.descriptor.contains("String;Ljava/lang/String;IIII"))
                {
                    continue;
                }
                let mut ir = lift_method(class, m, &names, &hierarchy).unwrap();
                deobfuscate_method(
                    &mut ir,
                    &Default::default(),
                    &Default::default(),
                    &Default::default(),
                    &hierarchy,
                );
                methods.push(vec![ir]);
            }
        }
        methods
    }

    #[test]
    fn connects_the_files_once_and_respects_an_existing_initializer() {
        let mut methods = cache_methods();
        assert!(connect(&mut methods));
        let block = methods
            .iter()
            .flatten()
            .flat_map(|m| &m.blocks)
            .find(|b| cache_files(&b.stmts).is_some())
            .unwrap();
        let (at, data, index) = cache_files(&block.stmts).unwrap();
        let IrStmt::PutStatic {
            value: IrExpr::NewObject { args, .. },
            ..
        } = &block.stmts[at + 1]
        else {
            panic!("missing archive store")
        };
        assert!(matches!(args.as_slice(),
            [IrExpr::IntConst(255), IrExpr::GetStatic {field: d, ..}, IrExpr::GetStatic {field: i, ..}, IrExpr::IntConst(1_500_000)] if (d, i) == (data, index)));
        let initialized = methods.clone();
        assert!(!connect(&mut methods));
        assert_eq!(methods, initialized);
    }
}
