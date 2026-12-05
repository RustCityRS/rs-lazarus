use super::*;

const LIST: &str = "java/util/List";
const LIST_DESC: &str = "Ljava/util/List;";
const COLLECTION: &str = "java/util/Collection";
const COLLECTION_DESC: &str = "Ljava/util/Collection;";
const ADD: &str = "(Ljava/lang/Object;)Z";
const ADD_ALL: &str = "(Ljava/util/Collection;)Z";
const LIST_ITERATOR: &str = "java/util/ListIterator";

fn list(name: &str) -> IrExpr {
    get("H", name, LIST_DESC)
}

fn allocate(field: &str, class: &str) -> IrStmt {
    put(
        "H",
        field,
        LIST_DESC,
        IrExpr::NewExternal {
            class: class.into(),
            ctor_desc: "()V".into(),
            args: vec![],
        },
    )
}

fn next(iterator: IrExpr) -> IrExpr {
    invoke(
        iterator,
        ITERATOR,
        "next",
        "()Ljava/lang/Object;",
        vec![],
        r(OBJECT),
    )
}

fn run(fields: &[(&str, &str, bool)], methods: Vec<IrMethod>) -> Generics {
    let signatures = methods
        .iter()
        .map(|m| (m.method_name.as_str(), m.descriptor.as_str(), true))
        .collect::<Vec<_>>();
    let classes = [
        class("N", OBJECT, &[], &[]),
        class("X", "N", &[], &[]),
        class("Y", "N", &[], &[]),
        class("Z", OBJECT, &[], &[]),
        class("H", OBJECT, fields, &signatures),
    ];
    let internal = classes.iter().map(|c| c.this_class.clone()).collect();
    find_generics(
        &classes,
        &[vec![], vec![], vec![], vec![], methods],
        &internal,
        &BTreeSet::new(),
        &HashMap::new(),
        &BTreeSet::new(),
    )
}

#[test]
fn collection_aliases_iterators_and_bulk_copies_use_the_inserted_types() {
    let fields = [
        ("src", LIST_DESC, true),
        ("alias", COLLECTION_DESC, true),
        ("dest", LIST_DESC, true),
    ];
    let alias = || get("H", "alias", COLLECTION_DESC);
    let iter = || {
        invoke(
            alias(),
            COLLECTION,
            "iterator",
            "()Ljava/util/Iterator;",
            vec![],
            r(ITERATOR),
        )
    };
    let list_iter = || {
        invoke(
            list("dest"),
            LIST,
            "listIterator",
            "()Ljava/util/ListIterator;",
            vec![],
            r(LIST_ITERATOR),
        )
    };
    let body = vec![
        allocate("src", "java/util/LinkedList"),
        allocate("dest", "java/util/ArrayList"),
        put("H", "alias", COLLECTION_DESC, list("src")),
        call(
            list("src"),
            LIST,
            "indexOf",
            "(Ljava/lang/Object;)I",
            vec![new("Z", "()V", vec![])],
        ),
        call(
            list("src"),
            LIST,
            "lastIndexOf",
            "(Ljava/lang/Object;)I",
            vec![new("Z", "()V", vec![])],
        ),
        call(alias(), COLLECTION, "add", ADD, vec![IrExpr::Null]),
        call(
            alias(),
            COLLECTION,
            "add",
            ADD,
            vec![new("X", "()V", vec![])],
        ),
        call(list("dest"), LIST, "addAll", ADD_ALL, vec![alias()]),
        call(
            list_iter(),
            LIST_ITERATOR,
            "add",
            "(Ljava/lang/Object;)V",
            vec![new("Y", "()V", vec![])],
        ),
    ];
    let g = run(&fields, vec![method("H", "run", "()V", true, body, None)]);
    assert_eq!(
        g.field_arg("H", "alias", COLLECTION_DESC).cloned(),
        class_arg("X")
    );
    assert_eq!(g.field_arg("H", "src", LIST_DESC).cloned(), class_arg("X"));
    assert_eq!(g.field_arg("H", "dest", LIST_DESC).cloned(), class_arg("N"));
    let k = ("H".into(), "run".into(), "()V".into());
    let previous = invoke(
        list_iter(),
        LIST_ITERATOR,
        "previous",
        "()Ljava/lang/Object;",
        vec![],
        r(OBJECT),
    );
    assert_eq!(
        g.narrowed_type(&k, &next(iter()), &HashMap::new()),
        Some(r("X"))
    );
    assert_eq!(
        g.narrowed_type(&k, &previous, &HashMap::new()),
        Some(r("N"))
    );
}

#[test]
fn mixed_writes_unknown_collections_and_escaped_views_keep_runtime_casts() {
    let names = ["mixed", "copy", "retained", "escaped"];
    let fields = names.map(|name| (name, LIST_DESC, true));
    let unknown = IrExpr::Local(
        LocalVar {
            slot: 0,
            bucket: TypeBucket::Ref,
        },
        r(COLLECTION),
    );
    let iter = |name| {
        invoke(
            list(name),
            LIST,
            "listIterator",
            "()Ljava/util/ListIterator;",
            vec![],
            r(LIST_ITERATOR),
        )
    };
    let mut body = vec![];
    for name in names {
        body.push(allocate(name, "java/util/LinkedList"));
        body.push(call(
            list(name),
            LIST,
            "add",
            ADD,
            vec![new("X", "()V", vec![])],
        ));
    }
    body.push(call(
        iter("mixed"),
        LIST_ITERATOR,
        "add",
        "(Ljava/lang/Object;)V",
        vec![new("Z", "()V", vec![])],
    ));
    body.push(call(
        list("copy"),
        LIST,
        "addAll",
        ADD_ALL,
        vec![unknown.clone()],
    ));
    body.push(call(
        unknown,
        COLLECTION,
        "addAll",
        ADD_ALL,
        vec![list("retained")],
    ));
    body.push(IrStmt::Expr(IrExpr::Invoke {
        kind: InvokeKind::Static,
        method: member("Foreign", "keep", "(Ljava/lang/Object;)V"),
        receiver: None,
        args: vec![iter("escaped")],
        ret_ty: IrType::Void,
    }));
    let desc = "(Ljava/util/Collection;)V";
    let g = run(&fields, vec![method("H", "run", desc, true, body, None)]);
    let k = ("H".into(), "run".into(), desc.into());
    for name in names {
        assert_eq!(g.field_arg("H", name, LIST_DESC), None, "{name}");
        assert_eq!(
            g.narrowed_type(&k, &next(iter(name)), &HashMap::new()),
            None,
            "{name}"
        );
    }
}

#[test]
fn copy_constructors_and_retain_all_preserve_only_proven_source_elements() {
    let fields = ["source", "copy", "probe"].map(|name| (name, LIST_DESC, true));
    for raw_source in [false, true] {
        let mut body = vec![
            allocate("source", "java/util/ArrayList"),
            allocate("probe", "java/util/ArrayList"),
            call(
                list("source"),
                LIST,
                "add",
                "(ILjava/lang/Object;)V",
                vec![IrExpr::IntConst(0), new("X", "()V", vec![])],
            ),
            call(
                list("probe"),
                LIST,
                "add",
                ADD,
                vec![new("Z", "()V", vec![])],
            ),
        ];
        if raw_source {
            body.push(IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Static,
                method: member("External", "mutate", "(Ljava/lang/Object;)V"),
                receiver: None,
                args: vec![list("source")],
                ret_ty: IrType::Void,
            }));
        }
        body.extend([
            put(
                "H",
                "copy",
                LIST_DESC,
                IrExpr::NewExternal {
                    class: "java/util/LinkedList".into(),
                    ctor_desc: collections::COPY_COLLECTION.into(),
                    args: vec![list("source")],
                },
            ),
            call(
                list("copy"),
                LIST,
                "retainAll",
                "(Ljava/util/Collection;)Z",
                vec![list("probe")],
            ),
            call(
                list("copy"),
                LIST,
                "add",
                ADD,
                vec![new("Y", "()V", vec![])],
            ),
        ]);
        let g = run(&fields, vec![method("H", "run", "()V", true, body, None)]);
        assert_eq!(
            g.field_arg("H", "source", LIST_DESC).cloned(),
            (!raw_source).then(|| Arg::Class("X".into()))
        );
        assert_eq!(
            g.field_arg("H", "copy", LIST_DESC).cloned(),
            (!raw_source).then(|| Arg::Class("N".into()))
        );
        assert_eq!(
            g.field_arg("H", "probe", LIST_DESC).cloned(),
            class_arg("Z")
        );
    }
}

#[test]
fn copied_nested_references_share_writes_and_raw_escapes_in_any_order() {
    let fields =
        ["outer", "middle", "copy", "inner", "read", "cycle"].map(|name| (name, LIST_DESC, true));
    let get = |owner| {
        invoke(
            list(owner),
            LIST,
            "get",
            "(I)Ljava/lang/Object;",
            vec![IrExpr::IntConst(0)],
            r(OBJECT),
        )
    };
    let copy = |from, to| {
        put(
            "H",
            to,
            LIST_DESC,
            IrExpr::NewExternal {
                class: "java/util/LinkedList".into(),
                ctor_desc: collections::COPY_COLLECTION.into(),
                args: vec![list(from)],
            },
        )
    };
    for leak in [false, true] {
        let mut reads = vec![put(
            "H",
            "read",
            LIST_DESC,
            IrExpr::CheckCast {
                expr: Box::new(get("copy")),
                target: r(LIST),
            },
        )];
        if leak {
            reads.push(IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Static,
                method: member("External", "retain", "(Ljava/lang/Object;)V"),
                receiver: None,
                args: vec![get("middle")],
                ret_ty: IrType::Void,
            }));
        }
        let methods = vec![
            method("H", "reads", "()V", true, reads, None),
            method(
                "H",
                "secondCopy",
                "()V",
                true,
                vec![copy("middle", "copy")],
                None,
            ),
            method(
                "H",
                "firstCopy",
                "()V",
                true,
                vec![copy("outer", "middle")],
                None,
            ),
            method(
                "H",
                "populate",
                "()V",
                true,
                vec![
                    allocate("inner", "java/util/ArrayList"),
                    allocate("outer", "java/util/ArrayList"),
                    call(
                        list("inner"),
                        LIST,
                        "add",
                        ADD,
                        vec![new("X", "()V", vec![])],
                    ),
                    call(list("outer"), LIST, "add", ADD, vec![list("inner")]),
                    allocate("cycle", "java/util/ArrayList"),
                    call(list("cycle"), LIST, "add", ADD, vec![list("cycle")]),
                ],
                None,
            ),
        ];
        let g = run(&fields, methods);
        let loc = |name: &str| Loc::Field("H".into(), name.into(), LIST_DESC.into());
        assert_eq!(
            g.nested_argument(&loc("read")),
            (!leak).then(|| Arg::Class("X".into())).as_ref()
        );
        // Declaration-only evidence never suppresses a JVM cast after reading the result.
        let key = ("H".into(), "reads".into(), "()V".into());
        assert_eq!(g.collection_read_type(&key, &get("read")), None);
        if let Some(cyclic) = g.nested_argument(&loc("cycle")) {
            assert!(matches!(cyclic, Arg::Class(_)));
        }
    }
}

#[test]
fn reused_read_cursor_keeps_the_backing_lists_independent() {
    let linked = "java/util/LinkedList";
    let linked_desc = "Ljava/util/LinkedList;";
    let cursor_desc = "Ljava/util/Iterator;";
    let fields = [
        ("pages", linked_desc, true),
        ("labels", LIST_DESC, true),
        ("cursor", cursor_desc, true),
    ];
    let pages = || get("H", "pages", linked_desc);
    let cursor = || get("H", "cursor", cursor_desc);
    let make_cursor = |receiver, owner| {
        invoke(
            receiver,
            owner,
            "iterator",
            "()Ljava/util/Iterator;",
            vec![],
            r(ITERATOR),
        )
    };
    let get_first = invoke(
        pages(),
        linked,
        "getFirst",
        "()Ljava/lang/Object;",
        vec![],
        r(OBJECT),
    );
    for write in [false, true] {
        let mut stmts = vec![
            put(
                "H",
                "pages",
                linked_desc,
                IrExpr::NewExternal {
                    class: linked.into(),
                    ctor_desc: "()V".into(),
                    args: vec![],
                },
            ),
            allocate("labels", "java/util/ArrayList"),
            call(pages(), linked, "add", ADD, vec![new("X", "()V", vec![])]),
            call(
                list("labels"),
                LIST,
                "add",
                ADD,
                vec![new("Z", "()V", vec![])],
            ),
            put("H", "cursor", cursor_desc, make_cursor(pages(), linked)),
            IrStmt::Expr(next(cursor())),
            put(
                "H",
                "cursor",
                cursor_desc,
                make_cursor(list("labels"), LIST),
            ),
            IrStmt::Expr(next(cursor())),
            IrStmt::Expr(get_first.clone()),
        ];
        if write {
            stmts.push(call(
                IrExpr::CheckCast {
                    expr: Box::new(cursor()),
                    target: r(LIST_ITERATOR),
                },
                LIST_ITERATOR,
                "add",
                "(Ljava/lang/Object;)V",
                vec![new("Y", "()V", vec![])],
            ));
        }
        let g = run(&fields, vec![method("H", "run", "()V", true, stmts, None)]);
        let k = ("H".into(), "run".into(), "()V".into());
        assert_eq!(
            g.field_arg("H", "pages", linked_desc).cloned(),
            (!write).then(|| Arg::Class("X".into()))
        );
        assert_eq!(
            g.field_arg("H", "labels", LIST_DESC).cloned(),
            (!write).then(|| Arg::Class("Z".into()))
        );
        assert_eq!(
            g.narrowed_type(&k, &get_first, &HashMap::new()),
            (!write).then(|| r("X"))
        );
        assert_eq!(g.narrowed_type(&k, &next(cursor()), &HashMap::new()), None);
    }
}

#[test]
fn external_interface_dispatch_can_supply_other_lists_and_retain_returned_iterators() {
    let fields = [
        ("src", LIST_DESC, true),
        ("saved", COLLECTION_DESC, true),
        ("outgoing", LIST_DESC, true),
    ];
    let factory = "()Ljava/util/Iterator;";
    let mut adapter = class("Adapter", "Base", &[], &[]);
    adapter.interfaces.push(COLLECTION.into());
    let classes = [
        class("X", OBJECT, &[], &[]),
        class(
            "Base",
            OBJECT,
            &[],
            &[("addAll", ADD_ALL, false), ("iterator", factory, false)],
        ),
        adapter,
        class("H", OBJECT, &fields, &[("run", "()V", true)]),
    ];
    let incoming = IrExpr::Local(
        LocalVar {
            slot: 1,
            bucket: TypeBucket::Ref,
        },
        r(COLLECTION),
    );
    let save = method(
        "Base",
        "addAll",
        ADD_ALL,
        false,
        vec![put("H", "saved", COLLECTION_DESC, incoming)],
        Some(IrExpr::IntConst(1)),
    );
    let iter = invoke(
        list("outgoing"),
        LIST,
        "iterator",
        factory,
        vec![],
        r(ITERATOR),
    );
    let view = method("Base", "iterator", factory, false, vec![], Some(iter));
    let mut body = vec![];
    for name in ["src", "outgoing"] {
        body.push(allocate(name, "java/util/ArrayList"));
        body.push(call(
            list(name),
            LIST,
            "add",
            ADD,
            vec![new("X", "()V", vec![])],
        ));
    }
    body.push(call(
        new("Adapter", "()V", vec![]),
        "Base",
        "addAll",
        ADD_ALL,
        vec![list("src")],
    ));
    let internal = classes.iter().map(|c| c.this_class.clone()).collect();
    let g = find_generics(
        &classes,
        &[
            vec![],
            vec![save, view],
            vec![],
            vec![method("H", "run", "()V", true, body, None)],
        ],
        &internal,
        &BTreeSet::new(),
        &HashMap::new(),
        &BTreeSet::new(),
    );
    assert_eq!(g.field_arg("H", "saved", COLLECTION_DESC), None);
    assert_eq!(g.field_arg("H", "outgoing", LIST_DESC), None);
}
