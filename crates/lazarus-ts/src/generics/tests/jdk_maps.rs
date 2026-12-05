use super::*;

const TABLE: &str = "java/util/Hashtable";
const MAP: &str = "java/util/Map";
const SET: &str = "java/util/Set";

fn field(name: &str, class: &str) -> IrExpr {
    get("Holder", name, &format!("L{class};"))
}

fn save(name: &str, class: &str, value: IrExpr) -> IrStmt {
    put("Holder", name, &format!("L{class};"), value)
}

fn read(receiver: IrExpr, class: &str, name: &str, returns: &str) -> IrExpr {
    invoke(
        receiver,
        class,
        name,
        &format!("()L{returns};"),
        vec![],
        r(returns),
    )
}

fn program(replacement: &str, copy_entries_to_array: bool) -> Generics {
    let fields = [
        ("table", "Ljava/util/Hashtable;", true),
        ("map", "Ljava/util/Map;", true),
        ("set", "Ljava/util/Set;", true),
        ("it", "Ljava/util/Iterator;", true),
        ("entry", "Ljava/util/Map$Entry;", true),
    ];
    let classes = [
        class("Key", OBJECT, &[], &[]),
        class("Value", OBJECT, &[], &[]),
        class("Other", OBJECT, &[], &[]),
        class("Holder", OBJECT, &fields, &[("run", "()V", true)]),
    ];
    // Exercise aliases discovered after uses of the views and a backing allocation
    // which has already moved from <clinit> to its field declaration.
    let mut body = vec![
        call(
            field("map", MAP),
            MAP,
            "remove",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            vec![new("Other", "()V", vec![])],
        ),
        call(
            field("map", MAP),
            MAP,
            "put",
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
            vec![new("Key", "()V", vec![]), new("Value", "()V", vec![])],
        ),
        call(
            field("entry", ENTRY),
            ENTRY,
            "setValue",
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            vec![new(replacement, "()V", vec![])],
        ),
        save(
            "entry",
            ENTRY,
            IrExpr::CheckCast {
                expr: Box::new(read(field("it", ITERATOR), ITERATOR, "next", OBJECT)),
                target: r(ENTRY),
            },
        ),
        save(
            "it",
            ITERATOR,
            read(field("set", SET), SET, "iterator", ITERATOR),
        ),
        save("set", SET, read(field("map", MAP), MAP, "entrySet", SET)),
        save("map", MAP, field("table", TABLE)),
    ];
    if copy_entries_to_array {
        body.push(call(
            field("set", SET),
            SET,
            "toArray",
            "()[Ljava/lang/Object;",
            vec![],
        ));
    }
    let hoisted = HashMap::from([(
        (
            "Holder".into(),
            "table".into(),
            "Ljava/util/Hashtable;".into(),
        ),
        IrExpr::NewExternal {
            class: TABLE.into(),
            ctor_desc: "()V".into(),
            args: vec![],
        },
    )]);
    let internal = classes.iter().map(|c| c.this_class.clone()).collect();
    find_generics(
        &classes,
        &[
            vec![],
            vec![],
            vec![],
            vec![method("Holder", "run", "()V", true, body, None)],
        ],
        &internal,
        &BTreeSet::new(),
        &hoisted,
        &BTreeSet::new(),
    )
}

#[test]
fn map_keys_values_entries_and_their_views_follow_independent_writes() {
    for replacement in ["Value", "Other"] {
        let g = program(replacement, false);
        let key = ("Holder".into(), "run".into(), "()V".into());
        let types = |expr| g.narrowed_type(&key, &expr, &HashMap::new());
        let value = (replacement == "Value").then(|| r("Value"));
        for (field, class) in [
            ("map", MAP),
            ("table", TABLE),
            ("set", SET),
            ("it", ITERATOR),
            ("entry", ENTRY),
        ] {
            assert_eq!(
                g.field_arg("Holder", field, &format!("L{class};")),
                Some(&Arg::Map {
                    key: Some(Box::new(Arg::Class("Key".into()))),
                    value: value.as_ref().map(|_| Box::new(Arg::Class("Value".into()))),
                }),
                "{field}"
            );
        }
        assert_eq!(
            types(read(field("it", ITERATOR), ITERATOR, "next", OBJECT)),
            Some(r(ENTRY))
        );
        assert_eq!(
            types(read(field("entry", ENTRY), ENTRY, "getKey", OBJECT)),
            Some(r("Key"))
        );
        assert_eq!(
            types(read(field("entry", ENTRY), ENTRY, "getValue", OBJECT)),
            value
        );
        let keys = read(
            field("table", TABLE),
            TABLE,
            "keys",
            "java/util/Enumeration",
        );
        assert_eq!(
            types(read(keys, "java/util/Enumeration", "nextElement", OBJECT)),
            Some(r("Key"))
        );
    }
}

#[test]
fn copying_live_entries_to_an_untracked_array_invalidates_the_map() {
    let g = program("Value", true);
    let key = ("Holder".into(), "run".into(), "()V".into());
    assert_eq!(
        g.field_arg("Holder", "table", "Ljava/util/Hashtable;"),
        None
    );
    assert_eq!(
        g.narrowed_type(
            &key,
            &read(field("entry", ENTRY), ENTRY, "getValue", OBJECT),
            &HashMap::new()
        ),
        None
    );
}

#[test]
fn returning_a_map_value_iterator_does_not_expose_the_map_for_writes() {
    let mut holder = class(
        "Holder",
        OBJECT,
        &[("map", "Ljava/util/Map;", true)],
        &[
            ("iterator", iterators::FACTORY, false),
            ("init", "()V", true),
        ],
    );
    holder.interfaces.push("java/lang/Iterable".into());
    let classes = [
        holder,
        class("Key", OBJECT, &[], &[]),
        class("Value", OBJECT, &[], &[]),
    ];
    let internal = classes.iter().map(|c| c.this_class.clone()).collect();
    let collection = "java/util/Collection";
    for (view, owner, expose_alias) in [
        ("values", collection, false),
        ("values", collection, true),
        ("entrySet", SET, false),
    ] {
        let cursor = read(
            read(field("map", MAP), MAP, view, owner),
            owner,
            "iterator",
            ITERATOR,
        );
        let mut factory = method(
            "Holder",
            "iterator",
            iterators::FACTORY,
            false,
            vec![],
            Some(cursor),
        );
        let mut values = factory.blocks[0].clone();
        values.id = 2;
        let mut empty = values.clone();
        empty.id = 1;
        factory.blocks[0].terminator = IrTerminator::CondBranch {
            cond: IrCondition::IsNull {
                is_null: true,
                expr: field("map", MAP),
            },
            true_target: empty.id,
            false_target: values.id,
        };
        let list = "java/util/List";
        let empty_list = IrExpr::Invoke {
            kind: InvokeKind::Static,
            receiver: None,
            args: vec![],
            method: member("java/util/Collections", "emptyList", "()Ljava/util/List;"),
            ret_ty: r(list),
        };
        empty.terminator = IrTerminator::Return(Some(read(empty_list, list, "iterator", ITERATOR)));
        factory.blocks.extend([empty, values]);
        let mut setup = vec![
            save(
                "map",
                MAP,
                IrExpr::NewExternal {
                    class: "java/util/HashMap".into(),
                    ctor_desc: "()V".into(),
                    args: vec![],
                },
            ),
            call(
                field("map", MAP),
                MAP,
                "put",
                "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                vec![new("Key", "()V", vec![]), new("Value", "()V", vec![])],
            ),
        ];
        if expose_alias {
            setup.push(IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Static,
                receiver: None,
                args: vec![field("map", MAP)],
                method: member("External", "keep", "(Ljava/lang/Object;)V"),
                ret_ty: IrType::Void,
            }));
        }
        let methods = [
            vec![factory, method("Holder", "init", "()V", true, setup, None)],
            vec![],
            vec![],
        ];
        let g = find_generics(
            &classes,
            &methods,
            &internal,
            &BTreeSet::new(),
            &HashMap::new(),
            &BTreeSet::new(),
        );
        if view == "values" && !expose_alias {
            assert_eq!(
                g.field_arg("Holder", "map", "Ljava/util/Map;"),
                Some(&Arg::Map {
                    key: Some(Box::new(Arg::Class("Key".into()))),
                    value: Some(Box::new(Arg::Class("Value".into()))),
                })
            );
            assert_eq!(
                g.iterator_interface_arg("Holder", "java/lang/Iterable"),
                Some(&Arg::Class("Value".into()))
            );
        } else {
            assert_eq!(g.field_arg("Holder", "map", "Ljava/util/Map;"), None);
            assert_eq!(
                g.iterator_interface_arg("Holder", "java/lang/Iterable"),
                None
            );
        }
    }
}
