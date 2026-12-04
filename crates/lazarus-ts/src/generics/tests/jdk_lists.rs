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
