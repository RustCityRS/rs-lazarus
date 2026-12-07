use super::*;
use lazarus_ir::IrParam;

pub(super) fn class_for(method: &IrMethod, interfaces: &[&str]) -> ClassFile {
    ClassFile {
        minor_version: 0,
        major_version: 52,
        constant_pool: ConstantPool { entries: vec![] },
        access_flags: AccessFlags(AccessFlags::PUBLIC),
        this_class: method.class_name.clone(),
        super_class: Some("java/lang/Object".into()),
        interfaces: interfaces.iter().map(|name| name.to_string()).collect(),
        fields: vec![],
        methods: vec![MethodInfo {
            access_flags: AccessFlags(if method.is_static {
                AccessFlags::STATIC
            } else {
                AccessFlags::PUBLIC
            }),
            name: method.method_name.clone(),
            descriptor: method.descriptor.clone(),
            code: None,
            exceptions: vec![],
            signature: None,
        }],
        source_file: None,
        signature: None,
        inner_classes: vec![],
    }
}

pub(super) fn method(
    owner: &str,
    name: &str,
    descriptor: &str,
    stmts: Vec<IrStmt>,
    ret: Option<IrExpr>,
) -> IrMethod {
    let signature = parse_method_descriptor(descriptor).unwrap();
    let is_static = name == "<clinit>";
    let mut slot = if is_static { 0 } else { 1 };
    let params = signature
        .params
        .into_iter()
        .map(|ty| {
            let param = IrParam {
                slot,
                ir_type: IrType::from_field_type(&ty),
                field_type: ty,
            };
            slot += u16::from(param.field_type.slot_size());
            param
        })
        .collect();
    IrMethod {
        class_name: owner.into(),
        method_name: name.into(),
        descriptor: descriptor.into(),
        is_static,
        params,
        return_type: signature.ret,
        blocks: vec![IrBlock {
            id: 0,
            start_pc: 0,
            stmts,
            terminator: IrTerminator::Return(ret),
            exception_edges: vec![],
            is_handler_entry: false,
            handler_catch_type: None,
        }],
        locals: BTreeMap::new(),
        stack_regs: BTreeMap::new(),
        slot_names: BTreeMap::new(),
        slot_origins: BTreeMap::new(),
    }
}

fn sort(descriptor: &str, args: Vec<IrExpr>) -> IrMethod {
    let call = IrExpr::Invoke {
        kind: InvokeKind::Static,
        method: MemberRef {
            owner: "java/util/Arrays".into(),
            name: "sort".into(),
            descriptor: descriptor.into(),
            is_interface: false,
        },
        receiver: None,
        args,
        ret_ty: IrType::Void,
    };
    method("Area", "<clinit>", "()V", vec![IrStmt::Expr(call)], None)
}

#[test]
fn comparator_can_cast_to_the_class_being_initialized() {
    // Mirrors the OSRS 235 initializer. The comparator's checkcast needs the initializing
    // class's exported constructor when Arrays.sort calls back into client code.
    let new = |class: &str| IrExpr::NewObject {
        class: class.into(),
        ctor_desc: "()V".into(),
        args: vec![],
    };
    let reference_sort = sort(
        "([Ljava/lang/Object;Ljava/util/Comparator;)V",
        vec![
            IrExpr::ArrayInit {
                elem: ArrayElemType::Ref("Area".into()),
                elements: vec![new("Area"), new("Area")],
            },
            new("AreaComparator"),
        ],
    );
    let primitive_sort = sort(
        "([I)V",
        vec![IrExpr::ArrayInit {
            elem: ArrayElemType::Int,
            elements: vec![IrExpr::IntConst(2), IrExpr::IntConst(1)],
        }],
    );
    let cast = IrExpr::CheckCast {
        expr: Box::new(IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Ref,
            },
            IrType::Ref("java/lang/Object".into()),
        )),
        target: IrType::Ref("Area".into()),
    };
    let compare = method(
        "AreaComparator",
        "compare",
        "(Ljava/lang/Object;Ljava/lang/Object;)I",
        vec![IrStmt::Expr(cast)],
        Some(IrExpr::IntConst(0)),
    );
    let classes = [
        class_for(&reference_sort, &[]),
        class_for(&compare, &["java/util/Comparator"]),
    ];
    let hierarchy = ClassHierarchy::from_classes(&classes);
    let internal = classes.iter().map(|cf| cf.this_class.clone()).collect();
    let resolver = NameResolver::build(&classes, &MappingSet::default());
    let promote = |clinit| {
        promote_clinits_by_def_graph(
            &classes,
            &[vec![clinit], vec![compare.clone()]],
            &resolver,
            &hierarchy,
            &internal,
            BTreeSet::from(["Area".into()]),
            &BTreeSet::new(),
            &HashMap::new(),
        )
    };
    let reference = promote(reference_sort);
    assert!(reference.lazy.contains("Area"));
    assert!(reference.callbacks.contains("Area"));

    let primitive = promote(primitive_sort);
    assert!(primitive.eager.contains("Area"));
    assert!(!primitive.callbacks.contains("Area"));
}

#[test]
fn static_construction_orders_its_constructors_transitive_dependencies() {
    let new = |class: &str| IrExpr::NewObject {
        class: class.into(),
        ctor_desc: "()V".into(),
        args: vec![],
    };
    let init = method(
        "Holder",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: MemberRef {
                owner: "Holder".into(),
                name: "decoder".into(),
                descriptor: "LDecoder;".into(),
                is_interface: false,
            },
            value: new("Decoder"),
        }],
        None,
    );
    let decoder = method(
        "Decoder",
        "<init>",
        "()V",
        vec![IrStmt::Expr(new("Table"))],
        None,
    );
    let table = method("Table", "<init>", "()V", vec![], None);
    let classes = [
        class_for(&init, &[]),
        class_for(&decoder, &[]),
        class_for(&table, &[]),
    ];
    let mut methods = vec![vec![init], vec![decoder], vec![table]];
    let native_ctors = [
        ("Decoder".into(), "()V".into()),
        ("Table".into(), "()V".into()),
    ]
    .into();
    let hoisted = hoist_field_initializers(&classes, &mut methods, &native_ctors);
    let hierarchy = ClassHierarchy::from_classes(&classes);
    let resolver = NameResolver::build(&classes, &MappingSet::default());
    let internal = classes.iter().map(|cf| cf.this_class.clone()).collect();
    let plan = promote_clinits_by_def_graph(
        &classes,
        &methods,
        &resolver,
        &hierarchy,
        &internal,
        ["Holder".into()].into(),
        &BTreeSet::new(),
        &hoisted,
    );
    assert!(plan.eager.contains("Holder"));
    assert!(plan.eval_first.contains(&("Holder".into(), "Table".into())));
    assert!(
        plan.eval_first
            .contains(&("Holder".into(), "Decoder".into()))
    );
}

#[test]
fn constructor_can_read_its_callers_static_field_after_class_definition() {
    let helper = IrExpr::NewObject {
        class: "Helper".into(),
        ctor_desc: "()V".into(),
        args: vec![],
    };
    let root = method(
        "Root",
        "<clinit>",
        "()V",
        vec![IrStmt::Expr(helper.clone())],
        None,
    );
    let ctor = method(
        "Helper",
        "<init>",
        "()V",
        vec![IrStmt::Expr(IrExpr::GetStatic {
            field: MemberRef {
                owner: "Root".into(),
                name: "colour".into(),
                descriptor: "I".into(),
                is_interface: false,
            },
            ty: IrType::Int,
        })],
        None,
    );
    let plan = |helper_base: &str,
                hoisted: HashMap<StaticFieldKey, IrExpr>,
                extra: Option<IrStmt>,
                read_at_startup: bool| {
        let mut ctor = ctor.clone();
        ctor.blocks[0].stmts.extend(extra);
        let mut helper_class = class_for(&ctor, &[]);
        helper_class.super_class = Some(helper_base.into());
        let mut classes = vec![class_for(&root, &[]), helper_class];
        let mut initializers = BTreeSet::from(["Root".into()]);
        let mut methods = vec![vec![root.clone()], vec![ctor]];
        if read_at_startup {
            let field = |owner: &str| MemberRef {
                owner: owner.into(),
                name: "colour".into(),
                descriptor: "I".into(),
                is_interface: false,
            };
            let alias = method(
                "Model",
                "<clinit>",
                "()V",
                vec![IrStmt::PutStatic {
                    field: field("Model"),
                    value: IrExpr::GetStatic {
                        field: field("Root"),
                        ty: IrType::Int,
                    },
                }],
                None,
            );
            initializers.insert("Model".into());
            classes.push(class_for(&alias, &[]));
            methods.push(vec![alias]);
        }
        let hierarchy = ClassHierarchy::from_classes(&classes);
        let internal = classes.iter().map(|cf| cf.this_class.clone()).collect();
        let resolver = NameResolver::build(&classes, &MappingSet::default());
        promote_clinits_by_def_graph(
            &classes,
            &methods,
            &resolver,
            &hierarchy,
            &internal,
            initializers,
            &BTreeSet::new(),
            &hoisted,
        )
    };

    let eager = plan("java/lang/Object", HashMap::new(), None, true);
    assert!(eager.after_class.contains("Root"));
    assert!(eager.eager.contains("Root"));
    assert!(eager.eval_first.contains(&("Root".into(), "Helper".into())));
    assert!(eager.eval_first.contains(&("Model".into(), "Root".into())));

    assert!(
        plan("java/lang/Object", HashMap::new(), None, false)
            .lazy
            .contains("Root")
    );

    // The subclass needs its base binding even before anyone calls its constructor.
    assert!(
        plan("Root", HashMap::new(), None, true)
            .lazy
            .contains("Root")
    );

    // Here the same constructor also runs inside Root's field declarations. Moving only
    // the remaining initializer after the class cannot make this earlier read safe.
    let field = ("Root".into(), "first".into(), "LHelper;".into());
    assert!(
        plan(
            "java/lang/Object",
            HashMap::from([(field, helper)]),
            None,
            true
        )
        .lazy
        .contains("Root")
    );

    // Advancing the helper constructor must not publish changes to another class early.
    let write_setting = IrStmt::PutStatic {
        field: MemberRef {
            owner: "Settings".into(),
            name: "brightness".into(),
            descriptor: "I".into(),
            is_interface: false,
        },
        value: IrExpr::IntConst(5),
    };
    assert!(
        plan(
            "java/lang/Object",
            HashMap::new(),
            Some(write_setting),
            true
        )
        .lazy
        .contains("Root")
    );
}

#[test]
fn enum_like_static_ctor_with_array_of_earlier_constants_is_hoisted_readonly_and_non_null() {
    use lazarus_ir::ArrayElemType;

    let fref = |name: &str| MemberRef {
        owner: "ModeGame".into(),
        name: name.into(),
        descriptor: "LModeGame;".into(),
        is_interface: false,
    };
    let get = |name: &str| IrExpr::GetStatic {
        field: fref(name),
        ty: IrType::Ref("ModeGame".into()),
    };
    let make_clinit = || {
        method(
            "ModeGame",
            "<clinit>",
            "()V",
            vec![
                IrStmt::PutStatic {
                    field: fref("A"),
                    value: IrExpr::NewObject {
                        class: "ModeGame".into(),
                        ctor_desc: "(I)V".into(),
                        args: vec![IrExpr::IntConst(0)],
                    },
                },
                IrStmt::PutStatic {
                    field: fref("B"),
                    value: IrExpr::NewObject {
                        class: "ModeGame".into(),
                        ctor_desc: "(I)V".into(),
                        args: vec![IrExpr::IntConst(1)],
                    },
                },
                IrStmt::PutStatic {
                    field: fref("ALL"),
                    value: IrExpr::NewObject {
                        class: "ModeGame".into(),
                        ctor_desc: "(I[LModeGame;)V".into(),
                        args: vec![
                            IrExpr::IntConst(7),
                            IrExpr::ArrayInit {
                                elem: ArrayElemType::Ref("ModeGame".into()),
                                elements: vec![get("A"), get("B")],
                            },
                        ],
                    },
                },
            ],
            None,
        )
    };
    let ctor_a = method("ModeGame", "<init>", "(I)V", vec![], None);
    let ctor_b = method("ModeGame", "<init>", "(I[LModeGame;)V", vec![], None);
    let field_info = |name: &str, flags: u16| FieldInfo {
        access_flags: AccessFlags(flags),
        name: name.into(),
        descriptor: "LModeGame;".into(),
        constant_value: None,
        signature: None,
    };
    let native_ctors: HashSet<(String, String)> = [
        ("ModeGame".into(), "(I)V".into()),
        ("ModeGame".into(), "(I[LModeGame;)V".into()),
    ]
    .into();

    // Case 1: ALL declared after A and B -> all 3 hoist, <clinit> empties, fields are non-null.
    let mut cf = class_for(&ctor_a, &[]);
    cf.fields = vec![
        field_info("A", AccessFlags::STATIC | AccessFlags::FINAL),
        field_info("B", AccessFlags::STATIC | AccessFlags::FINAL),
        field_info(
            "ALL",
            AccessFlags::PUBLIC | AccessFlags::STATIC | AccessFlags::FINAL,
        ),
    ];
    let classes = [cf];
    let mut methods = vec![vec![make_clinit(), ctor_a.clone(), ctor_b.clone()]];
    let hoisted = hoist_field_initializers(&classes, &mut methods, &native_ctors);
    assert_eq!(hoisted.len(), 3);
    assert!(methods[0][0].blocks[0].stmts.is_empty());

    let hierarchy = ClassHierarchy::from_classes(&classes);
    let sigs = lazarus_ir::find_non_null_signatures(
        &classes,
        &methods[0],
        &hierarchy,
        hoisted,
        &HashSet::new(),
    );
    for name in ["A", "B", "ALL"] {
        assert!(sigs.non_null_fields.contains(&(
            "ModeGame".into(),
            name.into(),
            "LModeGame;".into()
        )));
    }

    // Case 2: ALL declared before B -> forward reference prevents hoisting and rolls back all 3.
    let mut cf_bad = class_for(&ctor_a, &[]);
    cf_bad.fields = vec![
        field_info("A", AccessFlags::STATIC | AccessFlags::FINAL),
        field_info("ALL", AccessFlags::STATIC | AccessFlags::FINAL),
        field_info("B", AccessFlags::STATIC | AccessFlags::FINAL),
    ];
    let classes_bad = [cf_bad];
    let mut methods_bad = vec![vec![make_clinit(), ctor_a, ctor_b]];
    let hoisted_bad = hoist_field_initializers(&classes_bad, &mut methods_bad, &native_ctors);
    assert!(hoisted_bad.is_empty());
    assert_eq!(methods_bad[0][0].blocks[0].stmts.len(), 3);
}

#[test]
fn promoted_static_hoisting_reorders_self_refs_and_allows_cross_class_static_args() {
    use lazarus_ir::ArrayElemType;

    let ns_ref = |name: &str| MemberRef {
        owner: "Namespace".into(),
        name: name.into(),
        descriptor: "LNamespace;".into(),
        is_interface: false,
    };
    let mg_ref = |name: &str| MemberRef {
        owner: "ModeGame".into(),
        name: name.into(),
        descriptor: "LModeGame;".into(),
        is_interface: false,
    };
    let field_info = |name: &str, desc: &str| FieldInfo {
        access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::STATIC | AccessFlags::FINAL),
        name: name.into(),
        descriptor: desc.into(),
        constant_value: None,
        signature: None,
    };

    // Namespace declares LEGACY *before* RUNESCAPE in cf.fields, and LEGACY passes [RUNESCAPE].
    let ns_clinit = method(
        "Namespace",
        "<clinit>",
        "()V",
        vec![
            IrStmt::PutStatic {
                field: ns_ref("RUNESCAPE"),
                value: IrExpr::NewObject {
                    class: "Namespace".into(),
                    ctor_desc: "(I)V".into(),
                    args: vec![IrExpr::IntConst(0)],
                },
            },
            IrStmt::PutStatic {
                field: ns_ref("LEGACY"),
                value: IrExpr::NewObject {
                    class: "Namespace".into(),
                    ctor_desc: "(I[LNamespace;)V".into(),
                    args: vec![
                        IrExpr::IntConst(1),
                        IrExpr::ArrayInit {
                            elem: ArrayElemType::Ref("Namespace".into()),
                            elements: vec![IrExpr::GetStatic {
                                field: ns_ref("RUNESCAPE"),
                                ty: IrType::Ref("Namespace".into()),
                            }],
                        },
                    ],
                },
            },
        ],
        None,
    );
    let ns_ctor1 = method("Namespace", "<init>", "(I)V", vec![], None);
    let ns_ctor2 = method("Namespace", "<init>", "(I[LNamespace;)V", vec![], None);
    let mut ns_cf = class_for(&ns_ctor1, &[]);
    ns_cf.fields = vec![
        field_info("LEGACY", "LNamespace;"),
        field_info("RUNESCAPE", "LNamespace;"),
    ];

    // ModeGame passes Namespace.RUNESCAPE (cross-class GetStatic) into new ModeGame(...).
    let mg_clinit = method(
        "ModeGame",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mg_ref("RUNESCAPE"),
            value: IrExpr::NewObject {
                class: "ModeGame".into(),
                ctor_desc: "(Ljava/lang/String;LNamespace;)V".into(),
                args: vec![
                    IrExpr::StringConst("runescape".into()),
                    IrExpr::GetStatic {
                        field: ns_ref("RUNESCAPE"),
                        ty: IrType::Ref("Namespace".into()),
                    },
                ],
            },
        }],
        None,
    );
    let mg_ctor = method(
        "ModeGame",
        "<init>",
        "(Ljava/lang/String;LNamespace;)V",
        vec![],
        None,
    );
    let mut mg_cf = class_for(&mg_ctor, &[]);
    mg_cf.fields = vec![field_info("RUNESCAPE", "LModeGame;")];

    let mut classes = vec![ns_cf, mg_cf];
    let mut methods = vec![
        vec![ns_clinit, ns_ctor1, ns_ctor2],
        vec![mg_clinit, mg_ctor],
    ];
    let internal: BTreeSet<String> = ["Namespace".into(), "ModeGame".into()].into();
    let lazy: BTreeSet<String> = BTreeSet::new();
    let mut native_blocks: BTreeSet<String> = ["Namespace".into(), "ModeGame".into()].into();
    let after_class: BTreeSet<String> = BTreeSet::new();
    let async_methods: BTreeSet<MethodKey> = BTreeSet::new();
    let native_ctors: HashSet<(String, String)> = [
        ("Namespace".into(), "(I)V".into()),
        ("Namespace".into(), "(I[LNamespace;)V".into()),
        ("ModeGame".into(), "(Ljava/lang/String;LNamespace;)V".into()),
    ]
    .into();
    let mut hoisted: HashMap<StaticFieldKey, IrExpr> = HashMap::new();

    hoist_promoted_static_field_inits(
        &mut classes,
        &mut methods,
        &internal,
        &lazy,
        &mut native_blocks,
        &after_class,
        &async_methods,
        &native_ctors,
        &mut hoisted,
    );

    // Both Namespace and ModeGame were completely hoisted and removed from native_static_blocks.
    assert!(native_blocks.is_empty());
    assert!(methods[0][0].blocks[0].stmts.is_empty());
    assert!(methods[1][0].blocks[0].stmts.is_empty());
    assert_eq!(hoisted.len(), 3);
    // Namespace fields were reordered so RUNESCAPE precedes LEGACY.
    let ns_order: Vec<&str> = classes[0].fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(ns_order, vec!["RUNESCAPE", "LEGACY"]);
    // Topological order places Namespace before ModeGame.
    let resolver = NameResolver::build(&classes, &MappingSet::default());
    let topo = topological_class_order(&classes, &resolver, &internal, &hoisted, &BTreeSet::new());
    let topo_names: Vec<&str> = topo.iter().map(|c| c.this_class.as_str()).collect();
    assert_eq!(topo_names, vec!["Namespace", "ModeGame"]);
}

#[test]
fn promoted_static_hoisting_hoists_leading_prefix_before_trailing_static_block() {
    let lang_ref = |name: &str, desc: &str| MemberRef {
        owner: "Language".into(),
        name: name.into(),
        descriptor: desc.into(),
        is_interface: false,
    };
    let field_info = |name: &str, desc: &str| FieldInfo {
        access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::STATIC | AccessFlags::FINAL),
        name: name.into(),
        descriptor: desc.into(),
        constant_value: None,
        signature: None,
    };
    let clinit = method(
        "Language",
        "<clinit>",
        "()V",
        vec![
            IrStmt::PutStatic {
                field: lang_ref("ENGLISH", "LLanguage;"),
                value: IrExpr::NewObject {
                    class: "Language".into(),
                    ctor_desc: "(Ljava/lang/String;)V".into(),
                    args: vec![IrExpr::StringConst("en".into())],
                },
            },
            // Trailing non-hoistable call (e.g. BY_ID lookup table setup)
            IrStmt::PutStatic {
                field: lang_ref("BY_ID", "[LLanguage;"),
                value: IrExpr::Invoke {
                    kind: InvokeKind::Static,
                    method: MemberRef {
                        owner: "Language".into(),
                        name: "values".into(),
                        descriptor: "()[LLanguage;".into(),
                        is_interface: false,
                    },
                    receiver: None,
                    args: vec![],
                    ret_ty: IrType::Array(Box::new(lazarus_ir::ArrayElemType::Ref(
                        "Language".into(),
                    ))),
                },
            },
        ],
        None,
    );
    // Constructor calls java/lang/String.substring and new java/util/Locale(...)
    let ctor = method(
        "Language",
        "<init>",
        "(Ljava/lang/String;)V",
        vec![IrStmt::Expr(IrExpr::NewExternal {
            class: "java/util/Locale".into(),
            ctor_desc: "(Ljava/lang/String;)V".into(),
            args: vec![IrExpr::Invoke {
                kind: InvokeKind::Virtual,
                method: MemberRef {
                    owner: "java/lang/String".into(),
                    name: "substring".into(),
                    descriptor: "(II)Ljava/lang/String;".into(),
                    is_interface: false,
                },
                receiver: Some(Box::new(IrExpr::Local(
                    LocalVar {
                        slot: 1,
                        bucket: TypeBucket::Ref,
                    },
                    IrType::Ref("java/lang/String".into()),
                ))),
                args: vec![IrExpr::IntConst(0), IrExpr::IntConst(2)],
                ret_ty: IrType::Ref("java/lang/String".into()),
            }],
        })],
        None,
    );
    let mut cf = class_for(&ctor, &[]);
    cf.fields = vec![
        field_info("ENGLISH", "LLanguage;"),
        field_info("BY_ID", "[LLanguage;"),
    ];
    let mut classes = vec![cf];
    let mut methods = vec![vec![clinit, ctor]];
    let internal: BTreeSet<String> = ["Language".into()].into();
    let lazy: BTreeSet<String> = BTreeSet::new();
    let mut native_blocks: BTreeSet<String> = ["Language".into()].into();
    let after_class: BTreeSet<String> = BTreeSet::new();
    let async_methods: BTreeSet<MethodKey> = BTreeSet::new();
    let native_ctors: HashSet<(String, String)> =
        [("Language".into(), "(Ljava/lang/String;)V".into())].into();
    let mut hoisted: HashMap<StaticFieldKey, IrExpr> = HashMap::new();

    hoist_promoted_static_field_inits(
        &mut classes,
        &mut methods,
        &internal,
        &lazy,
        &mut native_blocks,
        &after_class,
        &async_methods,
        &native_ctors,
        &mut hoisted,
    );

    // Leading ENGLISH hoisted; BY_ID stays in static { ... }; native_blocks still keeps Language.
    assert!(hoisted.contains_key(&("Language".into(), "ENGLISH".into(), "LLanguage;".into())));
    assert!(!hoisted.contains_key(&("Language".into(), "BY_ID".into(), "[LLanguage;".into())));
    assert_eq!(methods[0][0].blocks[0].stmts.len(), 1);
    assert!(native_blocks.contains("Language"));

    // Hoisted call site keeps Language.<init>'s String parameter non-null.
    let hierarchy = ClassHierarchy::from_classes(&classes);
    let sigs = lazarus_ir::find_non_null_signatures(
        &classes,
        &methods[0],
        &hierarchy,
        hoisted,
        &HashSet::new(),
    );
    assert!(sigs.non_null_fields.contains(&(
        "Language".into(),
        "ENGLISH".into(),
        "LLanguage;".into()
    )));
    assert!(
        sigs.non_null_params
            .get(&(
                "Language".into(),
                "<init>".into(),
                "(Ljava/lang/String;)V".into()
            ))
            .is_some_and(|s| s.contains(&0))
    );
}

#[test]
fn promoted_static_hoisting_allows_lazy_cross_class_getstatic_arg_and_preserves_order() {
    let lang_ref = |name: &str, desc: &str| MemberRef {
        owner: "Language".into(),
        name: name.into(),
        descriptor: desc.into(),
        is_interface: false,
    };
    let field_info = |name: &str, desc: &str| FieldInfo {
        access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::STATIC | AccessFlags::FINAL),
        name: name.into(),
        descriptor: desc.into(),
        constant_value: None,
        signature: None,
    };
    let mode_live = MemberRef {
        owner: "ModeWhere".into(),
        name: "LIVE".into(),
        descriptor: "LModeWhere;".into(),
        is_interface: false,
    };
    let mode_wip = MemberRef {
        owner: "ModeWhere".into(),
        name: "WTWIP".into(),
        descriptor: "LModeWhere;".into(),
        is_interface: false,
    };
    let clinit = method(
        "Language",
        "<clinit>",
        "()V",
        vec![
            IrStmt::PutStatic {
                field: lang_ref("ENGLISH", "LLanguage;"),
                value: IrExpr::NewObject {
                    class: "Language".into(),
                    ctor_desc: "(Ljava/lang/String;LModeWhere;)V".into(),
                    args: vec![
                        IrExpr::StringConst("en".into()),
                        IrExpr::GetStatic {
                            field: mode_live,
                            ty: IrType::Ref("ModeWhere".into()),
                        },
                    ],
                },
            },
            IrStmt::PutStatic {
                field: lang_ref("DUTCH", "LLanguage;"),
                value: IrExpr::NewObject {
                    class: "Language".into(),
                    ctor_desc: "(Ljava/lang/String;LModeWhere;)V".into(),
                    args: vec![
                        IrExpr::StringConst("nl".into()),
                        IrExpr::GetStatic {
                            field: mode_wip,
                            ty: IrType::Ref("ModeWhere".into()),
                        },
                    ],
                },
            },
            IrStmt::PutStatic {
                field: lang_ref("BY_ID", "[LLanguage;"),
                value: IrExpr::Invoke {
                    kind: InvokeKind::Static,
                    method: MemberRef {
                        owner: "Language".into(),
                        name: "values".into(),
                        descriptor: "()[LLanguage;".into(),
                        is_interface: false,
                    },
                    receiver: None,
                    args: vec![],
                    ret_ty: IrType::Array(Box::new(lazarus_ir::ArrayElemType::Ref(
                        "Language".into(),
                    ))),
                },
            },
        ],
        None,
    );
    let ctor = method(
        "Language",
        "<init>",
        "(Ljava/lang/String;LModeWhere;)V",
        vec![],
        None,
    );
    let mut lang_cf = class_for(&ctor, &[]);
    // Declare DUTCH before ENGLISH to verify clinit evaluation order is restored for lazy deps.
    lang_cf.fields = vec![
        field_info("DUTCH", "LLanguage;"),
        field_info("ENGLISH", "LLanguage;"),
        field_info("BY_ID", "[LLanguage;"),
    ];
    let mut mode_cf = class_for(&method("ModeWhere", "<clinit>", "()V", vec![], None), &[]);
    mode_cf.fields = vec![
        field_info("LIVE", "LModeWhere;"),
        field_info("WTWIP", "LModeWhere;"),
    ];
    let mut classes = vec![lang_cf, mode_cf];
    let mut methods = vec![vec![clinit, ctor], vec![]];
    let internal: BTreeSet<String> = ["Language".into(), "ModeWhere".into()].into();
    let lazy: BTreeSet<String> = ["ModeWhere".into()].into();
    let mut native_blocks: BTreeSet<String> = ["Language".into()].into();
    let after_class: BTreeSet<String> = BTreeSet::new();
    let async_methods: BTreeSet<MethodKey> = BTreeSet::new();
    let native_ctors: HashSet<(String, String)> =
        [("Language".into(), "(Ljava/lang/String;LModeWhere;)V".into())].into();
    let mut hoisted: HashMap<StaticFieldKey, IrExpr> = HashMap::new();

    hoist_promoted_static_field_inits(
        &mut classes,
        &mut methods,
        &internal,
        &lazy,
        &mut native_blocks,
        &after_class,
        &async_methods,
        &native_ctors,
        &mut hoisted,
    );

    assert!(hoisted.contains_key(&("Language".into(), "ENGLISH".into(), "LLanguage;".into())));
    assert!(hoisted.contains_key(&("Language".into(), "DUTCH".into(), "LLanguage;".into())));
    assert!(!hoisted.contains_key(&("Language".into(), "BY_ID".into(), "[LLanguage;".into())));
    assert_eq!(classes[0].fields[0].name, "ENGLISH");
    assert_eq!(classes[0].fields[1].name, "DUTCH");
    assert_eq!(classes[0].fields[2].name, "BY_ID");
}

fn block(id: u32, stmts: Vec<IrStmt>, terminator: IrTerminator) -> IrBlock {
    IrBlock {
        id,
        start_pc: id,
        stmts,
        terminator,
        exception_edges: vec![],
        is_handler_entry: false,
        handler_catch_type: None,
    }
}

fn static_method(
    owner: &str,
    name: &str,
    descriptor: &str,
    stmts: Vec<IrStmt>,
    ret: Option<IrExpr>,
) -> IrMethod {
    let mut m = method(owner, name, descriptor, stmts, ret);
    m.is_static = true;
    for p in &mut m.params {
        p.slot = p.slot.saturating_sub(1);
    }
    m
}

#[test]
fn strip_dead_class_literal_caches_strips_monitor_only_self_guard_and_keeps_live_class_field() {
    let class_field_ref = |owner: &str, name: &str| MemberRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: "Ljava/lang/Class;".into(),
        is_interface: false,
    };
    let helper_ref = MemberRef {
        owner: "oc".into(),
        name: "class$".into(),
        descriptor: "(Ljava/lang/String;)Ljava/lang/Class;".into(),
        is_interface: false,
    };
    let helper = static_method(
        "oc",
        "class$",
        "(Ljava/lang/String;)Ljava/lang/Class;",
        vec![],
        Some(IrExpr::Invoke {
            kind: InvokeKind::Static,
            method: MemberRef {
                owner: "java/lang/Class".into(),
                name: "forName".into(),
                descriptor: "(Ljava/lang/String;)Ljava/lang/Class;".into(),
                is_interface: false,
            },
            receiver: None,
            args: vec![IrExpr::Local(
                lazarus_ir::LocalVar {
                    slot: 0,
                    bucket: lazarus_ir::TypeBucket::Ref,
                },
                IrType::Ref("java/lang/String".into()),
            )],
            ret_ty: IrType::Ref("java/lang/Class".into()),
        }),
    );
    let mut intern_ir = method("oc", "intern", "()Ljava/lang/Class;", vec![], None);
    intern_ir.blocks = vec![
        block(
            0,
            vec![],
            IrTerminator::CondBranch {
                cond: IrCondition::IsNull {
                    expr: IrExpr::GetStatic {
                        field: class_field_ref("oc", "deadClass"),
                        ty: IrType::Ref("java/lang/Class".into()),
                    },
                    is_null: true,
                },
                true_target: 1,
                false_target: 2,
            },
        ),
        block(
            1,
            vec![
                IrStmt::PutStatic {
                    field: class_field_ref("oc", "deadClass"),
                    value: IrExpr::Invoke {
                        kind: InvokeKind::Static,
                        method: helper_ref.clone(),
                        receiver: None,
                        args: vec![IrExpr::StringConst("oc".into())],
                        ret_ty: IrType::Ref("java/lang/Class".into()),
                    },
                },
                IrStmt::Expr(IrExpr::GetStatic {
                    field: class_field_ref("oc", "deadClass"),
                    ty: IrType::Ref("java/lang/Class".into()),
                }),
            ],
            IrTerminator::Goto(3),
        ),
        block(
            2,
            vec![IrStmt::Expr(IrExpr::GetStatic {
                field: class_field_ref("oc", "deadClass"),
                ty: IrType::Ref("java/lang/Class".into()),
            })],
            IrTerminator::Goto(3),
        ),
        block(
            3,
            vec![],
            IrTerminator::CondBranch {
                cond: IrCondition::IsNull {
                    expr: IrExpr::GetStatic {
                        field: class_field_ref("oc", "liveClass"),
                        ty: IrType::Ref("java/lang/Class".into()),
                    },
                    is_null: true,
                },
                true_target: 4,
                false_target: 5,
            },
        ),
        block(
            4,
            vec![IrStmt::PutStatic {
                field: class_field_ref("oc", "liveClass"),
                value: IrExpr::Invoke {
                    kind: InvokeKind::Static,
                    method: helper_ref,
                    receiver: None,
                    args: vec![IrExpr::StringConst("oc".into())],
                    ret_ty: IrType::Ref("java/lang/Class".into()),
                },
            }],
            IrTerminator::Goto(5),
        ),
        block(
            5,
            vec![],
            IrTerminator::Return(Some(IrExpr::GetStatic {
                field: class_field_ref("oc", "liveClass"),
                ty: IrType::Ref("java/lang/Class".into()),
            })),
        ),
    ];

    let cf = class_for(&helper, &[]);
    let classes = vec![cf];
    let hierarchy = ClassHierarchy::from_classes(&classes);
    let mut lifted = vec![vec![helper, intern_ir]];

    let stripped = lazarus_ir::strip_dead_class_literal_caches(&classes, &mut lifted, &hierarchy);
    assert!(stripped.contains(&("oc".into(), "deadClass".into(), "Ljava/lang/Class;".into())));
    assert!(!stripped.contains(&("oc".into(), "liveClass".into(), "Ljava/lang/Class;".into())));
    let mut remaining_fields = HashSet::new();
    collect_all_static_field_refs_method(&lifted[0][1], &mut remaining_fields);
    assert!(!remaining_fields.contains(&(
        "oc".into(),
        "deadClass".into(),
        "Ljava/lang/Class;".into()
    )));
    assert!(remaining_fields.contains(&(
        "oc".into(),
        "liveClass".into(),
        "Ljava/lang/Class;".into()
    )));
}

#[test]
fn intern_cache_factory_promotes_and_unscrambles_cyclic_clinits() {
    let sfield = |name: &str, desc: &str| FieldInfo {
        access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::STATIC),
        name: name.into(),
        descriptor: desc.into(),
        constant_value: None,
        signature: None,
    };
    let mref = |owner: &str, name: &str, desc: &str| MemberRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: desc.into(),
        is_interface: false,
    };
    let of_call = |lit: &str| IrExpr::Invoke {
        kind: InvokeKind::Static,
        method: mref("gf", "of", "(Ljava/lang/String;)Loc;"),
        receiver: None,
        args: vec![IrExpr::StringConst(lit.into())],
        ret_ty: IrType::Ref("oc".into()),
    };

    let rd_ctor = method("rd", "<init>", "(I)V", vec![], None);
    let rd_put = method("rd", "put", "(Loc;)V", vec![], None);
    let rd_clinit = method(
        "rd",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("rd", "s", "Loc;"),
            value: of_call("redstone"),
        }],
        None,
    );
    let mut rd_cf = class_for(&rd_clinit, &[]);
    rd_cf.fields = vec![sfield("s", "Loc;")];

    let ue_clinit = method(
        "ue",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("ue", "s", "Loc;"),
            value: of_call("ue_str"),
        }],
        None,
    );
    let ue_clear = static_method(
        "ue",
        "clear",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("ue", "internTable", "Lrd;"),
            value: IrExpr::Null,
        }],
        None,
    );
    let mut ue_cf = class_for(&ue_clinit, &[]);
    ue_cf.fields = vec![sfield("internTable", "Lrd;"), sfield("s", "Loc;")];

    let oc_ctor = method("oc", "<init>", "()V", vec![], None);
    let mut oc_intern = method("oc", "intern", "()Loc;", vec![], None);
    oc_intern.blocks = vec![
        block(
            0,
            vec![],
            IrTerminator::CondBranch {
                cond: IrCondition::IsNull {
                    expr: IrExpr::GetStatic {
                        field: mref("ue", "internTable", "Lrd;"),
                        ty: IrType::Ref("rd".into()),
                    },
                    is_null: true,
                },
                true_target: 1,
                false_target: 2,
            },
        ),
        block(
            1,
            vec![IrStmt::PutStatic {
                field: mref("ue", "internTable", "Lrd;"),
                value: IrExpr::NewObject {
                    class: "rd".into(),
                    ctor_desc: "(I)V".into(),
                    args: vec![IrExpr::IntConst(4096)],
                },
            }],
            IrTerminator::Goto(2),
        ),
        block(
            2,
            vec![IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Virtual,
                method: mref("rd", "put", "(Loc;)V"),
                receiver: Some(Box::new(IrExpr::GetStatic {
                    field: mref("ue", "internTable", "Lrd;"),
                    ty: IrType::Ref("rd".into()),
                })),
                args: vec![IrExpr::This("oc".into())],
                ret_ty: IrType::Void,
            })],
            IrTerminator::Return(Some(IrExpr::This("oc".into()))),
        ),
    ];
    let oc_clinit = method(
        "oc",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("oc", "s", "Loc;"),
            value: of_call("username"),
        }],
        None,
    );
    let mut oc_cf = class_for(&oc_clinit, &[]);
    oc_cf.fields = vec![sfield("s", "Loc;")];

    let gf_of = static_method(
        "gf",
        "of",
        "(Ljava/lang/String;)Loc;",
        vec![],
        Some(IrExpr::Invoke {
            kind: InvokeKind::Virtual,
            method: mref("oc", "intern", "()Loc;"),
            receiver: Some(Box::new(IrExpr::NewObject {
                class: "oc".into(),
                ctor_desc: "()V".into(),
                args: vec![],
            })),
            args: vec![],
            ret_ty: IrType::Ref("oc".into()),
        }),
    );
    let gf_clinit = method(
        "gf",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("gf", "s", "Loc;"),
            value: of_call("use"),
        }],
        None,
    );
    let mut gf_cf = class_for(&gf_clinit, &[]);
    gf_cf.fields = vec![sfield("s", "Loc;")];

    let ce_clinit = method(
        "ce",
        "<clinit>",
        "()V",
        vec![
            IrStmt::PutStatic {
                field: mref("ce", "en", "Loc;"),
                value: of_call("hello"),
            },
            IrStmt::PutStatic {
                field: mref("ce", "active", "Loc;"),
                value: IrExpr::GetStatic {
                    field: mref("ce", "en", "Loc;"),
                    ty: IrType::Ref("oc".into()),
                },
            },
            IrStmt::PutStatic {
                field: mref("ce", "table", "Lrd;"),
                value: IrExpr::NewObject {
                    class: "rd".into(),
                    ctor_desc: "(I)V".into(),
                    args: vec![IrExpr::IntConst(4096)],
                },
            },
        ],
        None,
    );
    let mut ce_cf = class_for(&ce_clinit, &[]);
    ce_cf.fields = vec![
        sfield("active", "Loc;"),
        sfield("table", "Lrd;"),
        sfield("en", "Loc;"),
    ];

    let mut classes = vec![rd_cf, ue_cf, oc_cf, gf_cf, ce_cf];
    let mut lifted = vec![
        vec![rd_ctor, rd_put, rd_clinit],
        vec![ue_clinit, ue_clear],
        vec![oc_ctor, oc_intern, oc_clinit],
        vec![gf_of, gf_clinit],
        vec![ce_clinit],
    ];
    let mut resolver = NameResolver::build(&classes, &MappingSet::default());
    let mut hierarchy = ClassHierarchy::from_classes(&classes);
    let mut internal: BTreeSet<String> = classes.iter().map(|c| c.this_class.clone()).collect();
    let async_methods: BTreeSet<MethodKey> = BTreeSet::new();
    let mut hoisted: HashMap<StaticFieldKey, IrExpr> = HashMap::new();

    let all_clinits: BTreeSet<String> = internal.clone();
    let mut plan = promote_clinits_by_def_graph(
        &classes,
        &lifted,
        &resolver,
        &hierarchy,
        &internal,
        all_clinits,
        &async_methods,
        &hoisted,
    );
    assert!(plan.callbacks.is_empty());
    assert!(plan.eager.contains("ce"));
    assert!(plan.intern_factories.contains(&(
        "gf".into(),
        "of".into(),
        "(Ljava/lang/String;)Loc;".into()
    )));

    let mut cyclic: BTreeSet<String> = plan.lazy.union(&plan.after_class).cloned().collect();
    assert!(unscatter_cyclic_clinit_statics(
        &mut classes,
        &mut lifted,
        &mut resolver,
        &mut hierarchy,
        &mut internal,
        &mut cyclic,
        &plan.callbacks,
        &plan.intern_factories,
        &async_methods,
        &mut hoisted,
    ));

    let all_clinits2: BTreeSet<String> = classes
        .iter()
        .filter(|c| c.methods.iter().any(|m| m.name == "<clinit>"))
        .map(|c| c.this_class.clone())
        .collect();
    plan = promote_clinits_by_def_graph(
        &classes,
        &lifted,
        &resolver,
        &hierarchy,
        &internal,
        all_clinits2,
        &async_methods,
        &hoisted,
    );
    assert!(
        plan.lazy.is_empty(),
        "expected zero lazy clinits after unscrambling, got {:?}",
        plan.lazy
    );

    let native_ctors: HashSet<(String, String)> =
        [("rd".into(), "(I)V".into()), ("oc".into(), "()V".into())].into();
    let mut native_blocks = plan.eager.clone();
    hoist_promoted_static_field_inits(
        &mut classes,
        &mut lifted,
        &internal,
        &plan.lazy,
        &mut native_blocks,
        &plan.after_class,
        &async_methods,
        &native_ctors,
        &mut hoisted,
    );
    assert!(!native_blocks.contains("ce"));
    assert!(hoisted.contains_key(&("ce".into(), "en".into(), "Loc;".into())));
    assert!(hoisted.contains_key(&("ce".into(), "active".into(), "Loc;".into())));
    assert!(hoisted.contains_key(&("ce".into(), "table".into(), "Lrd;".into())));
    let ce_field_names: Vec<&str> = classes
        .iter()
        .find(|c| c.this_class == "ce")
        .unwrap()
        .fields
        .iter()
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(ce_field_names, vec!["en", "active", "table"]);
}

#[test]
fn stateful_counter_static_is_not_treated_as_intern_cache() {
    let mref = |owner: &str, name: &str, desc: &str| MemberRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: desc.into(),
        is_interface: false,
    };
    let alloc = static_method(
        "Ids",
        "alloc",
        "()I",
        vec![],
        Some(IrExpr::PostIncStatic {
            field: mref("Ids", "next", "I"),
            delta: 1,
        }),
    );
    let clinit = method(
        "Consumer",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("Consumer", "id", "I"),
            value: IrExpr::Invoke {
                kind: InvokeKind::Static,
                method: mref("Ids", "alloc", "()I"),
                receiver: None,
                args: vec![],
                ret_ty: IrType::Int,
            },
        }],
        None,
    );
    let classes = vec![class_for(&alloc, &[]), class_for(&clinit, &[])];
    let lifted = vec![vec![alloc], vec![clinit]];
    let resolver = NameResolver::build(&classes, &MappingSet::default());
    let hierarchy = ClassHierarchy::from_classes(&classes);
    let internal: BTreeSet<String> = ["Ids".into(), "Consumer".into()].into();
    let plan = promote_clinits_by_def_graph(
        &classes,
        &lifted,
        &resolver,
        &hierarchy,
        &internal,
        ["Consumer".into()].into(),
        &BTreeSet::new(),
        &HashMap::new(),
    );
    assert!(plan.lazy.contains("Consumer"));
    assert!(plan.intern_factories.is_empty());
}

#[test]
fn shutdown_nullout_helper_does_not_mark_immutable_clinit_table_mutable() {
    let mref = |owner: &str, name: &str, desc: &str| MemberRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: desc.into(),
        is_interface: false,
    };
    let sfield = |name: &str, desc: &str| FieldInfo {
        access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::STATIC),
        name: name.into(),
        descriptor: desc.into(),
        constant_value: None,
        signature: None,
    };
    let table_clinit = method(
        "Trig",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("Trig", "sin", "[I"),
            value: IrExpr::NewArray {
                elem: lazarus_ir::ArrayElemType::Int,
                length: Box::new(IrExpr::IntConst(2048)),
            },
        }],
        None,
    );
    let table_clear = static_method(
        "Trig",
        "clear",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("Trig", "sin", "[I"),
            value: IrExpr::Null,
        }],
        None,
    );
    let user_clinit = method(
        "Model",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("Model", "sinRef", "[I"),
            value: IrExpr::GetStatic {
                field: mref("Trig", "sin", "[I"),
                ty: IrType::Array(Box::new(lazarus_ir::ArrayElemType::Int)),
            },
        }],
        None,
    );
    let mut trig_cf = class_for(&table_clinit, &[]);
    trig_cf.fields = vec![sfield("sin", "[I")];
    let mut model_cf = class_for(&user_clinit, &[]);
    model_cf.fields = vec![sfield("sinRef", "[I")];

    let classes = vec![trig_cf, model_cf];
    let lifted = vec![vec![table_clinit, table_clear], vec![user_clinit]];
    let resolver = NameResolver::build(&classes, &MappingSet::default());
    let hierarchy = ClassHierarchy::from_classes(&classes);
    let internal: BTreeSet<String> = ["Trig".into(), "Model".into()].into();

    let plan = promote_clinits_by_def_graph(
        &classes,
        &lifted,
        &resolver,
        &hierarchy,
        &internal,
        internal.clone(),
        &BTreeSet::new(),
        &HashMap::new(),
    );
    assert!(plan.eager.contains("Trig"));
    assert!(plan.eager.contains("Model"));
    assert!(plan.lazy.is_empty());
}

#[test]
fn static_factory_with_new_array_arg_hoists_onto_field_declaration() {
    let mref = |owner: &str, name: &str, desc: &str| MemberRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: desc.into(),
        is_interface: false,
    };
    let factory_m = method(
        "Factory",
        "create",
        "(I[Ljava/lang/Object;)[Ljava/lang/Object;",
        vec![],
        Some(IrExpr::Null),
    );
    let holder_clinit = method(
        "Holder",
        "<clinit>",
        "()V",
        vec![IrStmt::PutStatic {
            field: mref("Holder", "item", "[Ljava/lang/Object;"),
            value: IrExpr::Invoke {
                kind: InvokeKind::Static,
                method: mref(
                    "Factory",
                    "create",
                    "(I[Ljava/lang/Object;)[Ljava/lang/Object;",
                ),
                receiver: None,
                args: vec![
                    IrExpr::IntConst(449),
                    IrExpr::NewArray {
                        elem: lazarus_ir::ArrayElemType::Ref("java/lang/Object".into()),
                        length: Box::new(IrExpr::IntConst(2)),
                    },
                ],
                ret_ty: IrType::Array(Box::new(lazarus_ir::ArrayElemType::Ref(
                    "java/lang/Object".into(),
                ))),
            },
        }],
        None,
    );
    let factory_cf = class_for(&factory_m, &[]);
    let mut holder_cf = class_for(&holder_clinit, &[]);
    holder_cf.fields = vec![lazarus_classfile::FieldInfo {
        access_flags: AccessFlags(AccessFlags::STATIC),
        name: "item".into(),
        descriptor: "[Ljava/lang/Object;".into(),
        constant_value: None,
        signature: None,
    }];
    let mut classes = vec![factory_cf, holder_cf];
    let mut lifted = vec![vec![factory_m], vec![holder_clinit]];
    let internal: BTreeSet<String> = ["Factory".into(), "Holder".into()].into();
    let mut native_static_blocks: BTreeSet<String> = ["Holder".into()].into();
    let mut hoisted: HashMap<(String, String, String), IrExpr> = HashMap::new();
    hoist_promoted_static_field_inits(
        &mut classes,
        &mut lifted,
        &internal,
        &BTreeSet::new(),
        &mut native_static_blocks,
        &BTreeSet::new(),
        &BTreeSet::new(),
        &HashSet::new(),
        &mut hoisted,
    );
    assert!(hoisted.contains_key(&("Holder".into(), "item".into(), "[Ljava/lang/Object;".into())));
    assert!(
        !native_static_blocks.contains("Holder"),
        "empty static block should be dropped once all factory inits hoist"
    );
}
