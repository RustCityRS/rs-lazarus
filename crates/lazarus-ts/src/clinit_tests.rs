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
