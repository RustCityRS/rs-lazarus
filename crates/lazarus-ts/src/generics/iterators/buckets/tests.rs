use super::*;
use lazarus_classfile::archive::load_archive;
use lazarus_ir::{ClassHierarchy, deobfuscate_method, lift_method};
use std::path::Path;

#[test]
fn guarded_bucket_reads_require_the_reset_and_matching_sentinel_transitions() {
    let jar = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/osrs/235/client.jar");
    let classes: Vec<_> = load_archive(jar)
        .unwrap()
        .classes
        .into_iter()
        .filter(|c| matches!(c.this_class.as_str(), "qo" | "qu" | "vc"))
        .collect();
    let hierarchy = ClassHierarchy::from_classes(&classes);
    let internal = classes.iter().map(|cf| cf.this_class.clone()).collect();
    let method = |owner: &str, name: &str| {
        let cf = classes.iter().find(|cf| cf.this_class == owner).unwrap();
        let info = cf.methods.iter().find(|m| m.name == name).unwrap();
        let mut ir = lift_method(cf, info, &internal, &hierarchy).unwrap();
        deobfuscate_method(
            &mut ir,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &hierarchy,
        );
        ir
    };
    let field = |owner: &str, name: &str, descriptor: &str| MemberRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
        is_interface: false,
    };
    let layout = ListLayout {
        heads: HashSet::from([field("qu", "ag", "[Lvc;")]),
        links: HashSet::from([field("vc", "eq", "Lvc;"), field("vc", "es", "Lvc;")]),
    };
    let (mut reset, mut check, mut read) = (
        method("qo", "av"),
        method("qo", "hasNext"),
        method("qo", "next"),
    );
    assert!(guarded_reset(&reset, &check, &read, &layout));
    let table_methods: Vec<_> = classes
        .iter()
        .find(|c| c.this_class == "qu")
        .unwrap()
        .methods
        .iter()
        .map(|m| method("qu", &m.name))
        .collect();
    assert!(confined_storage(
        &Generics::default(),
        "qo",
        &layout,
        &[table_methods]
    ));
    let IrExpr::ArrayLoad { array: heads, .. } = BucketCursor::from_reset(&reset, &layout)
        .unwrap()
        .current_head
    else {
        unreachable!()
    };
    let mut leak = method("qu", "iterator");
    let alias = lazarus_ir::LocalVar {
        slot: 1,
        bucket: lazarus_ir::TypeBucket::Ref,
    };
    leak.blocks[0].stmts = vec![IrStmt::AssignLocal {
        dst: alias,
        value: (*heads).clone(),
    }];
    leak.blocks[0].terminator = IrTerminator::Return(Some(IrExpr::Local(alias, heads.ty())));
    assert!(!confined_storage(
        &Generics::default(),
        "qo",
        &layout,
        &[vec![leak]]
    ));
    // A third class can corrupt the chain even before iterator() resets the cursor.
    let mut alien = reset.clone();
    alien.class_name = "Foreign".into();
    assert!(!confined_storage(
        &Generics::default(),
        "qo",
        &layout,
        &[vec![alien.clone()]]
    ));
    alien.blocks[0].stmts = vec![IrStmt::PutField {
        receiver: IrExpr::Null,
        field: field("vc", "eq", "Lvc;"),
        value: IrExpr::Null,
    }];
    assert!(!confined_storage(
        &Generics::default(),
        "qo",
        &layout,
        &[vec![alien.clone()]]
    ));
    alien.class_name = "vc".into();
    assert!(confined_storage(
        &Generics::default(),
        "qo",
        &layout,
        &[vec![alien]]
    ));
    let resets = HashSet::from([("qo".into(), "av".into(), "()V".into())]);
    let mut factory = method("qu", "iterator");
    assert!(factory_resets(&factory, &resets));
    factory.blocks[0].stmts.clear();
    assert!(!factory_resets(&factory, &resets));

    // An empty bucket must leave the cursor on that bucket's sentinel before continuing.
    let empty = check
        .blocks
        .iter()
        .position(|b| matches!(b.terminator, IrTerminator::Goto(_)) && !b.stmts.is_empty())
        .unwrap();
    let removed = std::mem::take(&mut check.blocks[empty].stmts);
    assert!(!guarded_reset(&reset, &check, &read, &layout));
    check.blocks[empty].stmts = removed;

    // The guarded next branch must return the old node seen by hasNext.
    let entry = read.blocks.first().unwrap();
    let ready = BucketCursor::from_reset(&reset, &layout).unwrap();
    let (_, id) = ready.compare(entry, &ready.cursor).unwrap();
    let block = read.blocks.iter_mut().find(|b| b.id == id).unwrap();
    block.terminator = IrTerminator::Return(Some(ready.current_head));
    assert!(!guarded_reset(&reset, &check, &read, &layout));

    let read = method("qo", "next");
    reset.blocks[0].stmts.retain(|s| {
        !matches!(
            s,
            IrStmt::PutField {
                value: IrExpr::IntConst(1),
                ..
            }
        )
    });
    assert!(!guarded_reset(&reset, &check, &read, &layout));
}
