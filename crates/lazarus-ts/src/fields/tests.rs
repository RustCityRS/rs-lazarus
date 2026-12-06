use super::{FieldFacts, find_field_facts};
use crate::clinit_tests::{class_for, method};
use lazarus_classfile::{AccessFlags, ClassFile, FieldInfo, MemberRef};
use lazarus_ir::{
    ClassHierarchy, CmpOp, IrBlock, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, IrType,
    LocalVar, TypeBucket, find_non_null_signatures_with_ctor_fields,
};

fn field(owner: &str, name: &str, desc: &str) -> MemberRef {
    MemberRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: desc.into(),
        is_interface: false,
    }
}

fn field_info(member: MemberRef, flags: u16) -> FieldInfo {
    FieldInfo {
        access_flags: AccessFlags(flags),
        name: member.name,
        descriptor: member.descriptor,
        constant_value: None,
        signature: None,
    }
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

fn child_field() -> MemberRef {
    field("Owner", "child", "LChild;")
}

fn assign_child() -> IrStmt {
    IrStmt::PutField {
        receiver: IrExpr::This("Owner".into()),
        field: child_field(),
        value: IrExpr::NewObject {
            class: "Child".into(),
            ctor_desc: "(LOwner;)V".into(),
            args: vec![IrExpr::This("Owner".into())],
        },
    }
}

fn read_child(observer: &str, receiver: IrExpr) -> IrStmt {
    IrStmt::PutField {
        receiver: IrExpr::This(observer.into()),
        field: field(observer, "observed", "LChild;"),
        value: IrExpr::GetField {
            receiver: Box::new(receiver),
            field: child_field(),
            ty: IrType::Ref("Child".into()),
        },
    }
}

fn child_is_ctor_assigned(blocks: Vec<IrBlock>, child_body: Vec<IrStmt>) -> bool {
    let mut owner = method("Owner", "<init>", "(I)V", vec![], None);
    owner.blocks = blocks;
    let child = method("Child", "<init>", "(LOwner;)V", child_body, None);
    let mut owner_class = class_for(&owner, &[]);
    owner_class.fields.push(field_info(child_field(), 0));
    let mut child_class = class_for(&child, &[]);
    for class in [&mut owner_class, &mut child_class] {
        class.fields.push(field_info(
            field(&class.this_class, "observed", "LChild;"),
            0,
        ));
    }
    child_class.fields.push(field_info(
        field("Child", "published", "LOwner;"),
        AccessFlags::STATIC,
    ));
    let facts = field_facts(&[owner_class, child_class], &[vec![owner], vec![child]]);
    facts
        .ctor_assigned
        .contains(&("Owner".into(), "child".into(), "LChild;".into()))
}

fn field_facts(classes: &[ClassFile], irs: &[Vec<IrMethod>]) -> FieldFacts {
    let constructors = irs
        .iter()
        .flatten()
        .filter(|m| m.method_name == "<init>")
        .map(|m| (m.class_name.clone(), m.descriptor.clone()))
        .collect();
    find_field_facts(
        classes,
        irs,
        &constructors,
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &Default::default(),
    )
}

fn branch_on_count(yes: u32, no: u32) -> IrTerminator {
    IrTerminator::CondBranch {
        cond: IrCondition::IntCmp {
            op: CmpOp::Gt,
            lhs: IrExpr::Local(
                LocalVar {
                    slot: 1,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            ),
            rhs: IrExpr::IntConst(0),
        },
        true_target: yes,
        false_target: no,
    }
}

#[test]
fn a_zero_trip_loop_only_guarantees_the_assignment_after_it() {
    let with_loop = |mut body: Vec<IrStmt>, after| {
        body.push(IrStmt::Expr(IrExpr::PostIncLocal {
            var: LocalVar {
                slot: 1,
                bucket: TypeBucket::Int,
            },
            delta: -1,
        }));
        vec![
            block(0, vec![], IrTerminator::Goto(1)),
            block(1, vec![], branch_on_count(2, 3)),
            block(2, body, IrTerminator::Goto(1)),
            block(3, after, IrTerminator::Return(None)),
        ]
    };
    assert!(child_is_ctor_assigned(
        with_loop(vec![], vec![assign_child()]),
        vec![]
    ));
    assert!(!child_is_ctor_assigned(
        with_loop(vec![assign_child()], vec![]),
        vec![]
    ));
}

#[test]
fn an_early_return_or_field_read_needs_the_java_default() {
    let early_return = vec![
        block(0, vec![], branch_on_count(1, 2)),
        block(1, vec![], IrTerminator::Return(None)),
        block(2, vec![assign_child()], IrTerminator::Return(None)),
    ];
    assert!(!child_is_ctor_assigned(early_return, vec![]));
    let early_read = vec![block(
        0,
        vec![
            read_child("Owner", IrExpr::This("Owner".into())),
            assign_child(),
        ],
        IrTerminator::Return(None),
    )];
    assert!(!child_is_ctor_assigned(early_read, vec![]));
}

#[test]
fn a_child_constructor_may_observe_or_publish_its_owner_before_assignment() {
    let owner = IrExpr::Local(
        LocalVar {
            slot: 1,
            bucket: TypeBucket::Ref,
        },
        IrType::Ref("Owner".into()),
    );
    let read = read_child("Child", owner.clone());
    let publish = IrStmt::PutStatic {
        field: field("Child", "published", "LOwner;"),
        value: owner,
    };
    for action in [read, publish] {
        let body = vec![block(0, vec![assign_child()], IrTerminator::Return(None))];
        assert!(!child_is_ctor_assigned(body, vec![action]));
    }
}

#[test]
fn a_later_subclass_write_can_clear_a_constructor_initialized_field() {
    let fields = [child_field(), field("Owner", "clearable", "LChild;")];
    let initialize = fields
        .iter()
        .map(|field| IrStmt::PutField {
            receiver: IrExpr::This("Owner".into()),
            field: field.clone(),
            value: IrExpr::NewObject {
                class: "Child".into(),
                ctor_desc: "()V".into(),
                args: vec![],
            },
        })
        .collect();
    let owner = method("Owner", "<init>", "()V", initialize, None);
    let child = method("Child", "<init>", "()V", vec![], None);
    let clear = method(
        "SubOwner",
        "clear",
        "()V",
        vec![IrStmt::PutField {
            receiver: IrExpr::This("SubOwner".into()),
            field: field("SubOwner", "clearable", "LChild;"),
            value: IrExpr::Null,
        }],
        None,
    );
    let mut owner_class = class_for(&owner, &[]);
    owner_class
        .fields
        .extend(fields.map(|field| field_info(field, 0)));
    let mut subclass = class_for(&clear, &[]);
    subclass.super_class = Some("Owner".into());
    let classes = [owner_class, class_for(&child, &[]), subclass];
    let irs = [vec![owner], vec![child], vec![clear]];
    let facts = field_facts(&classes, &irs);
    let signatures = find_non_null_signatures_with_ctor_fields(
        &classes,
        &irs.into_iter().flatten().collect::<Vec<_>>(),
        &ClassHierarchy::from_classes(&classes),
        Default::default(),
        &facts.ctor_assigned,
    );
    for (name, stays_non_null) in [("child", true), ("clearable", false)] {
        let key = ("Owner".into(), name.into(), "LChild;".into());
        assert!(facts.ctor_assigned.contains(&key));
        assert_eq!(facts.readonly.contains(&key), stays_non_null);
        assert_eq!(signatures.non_null_fields.contains(&key), stays_non_null);
    }
}

#[test]
fn a_subclass_finalizer_can_read_a_field_if_its_base_constructor_throws() {
    let set_slots = IrStmt::PutField {
        receiver: IrExpr::This("Owner".into()),
        field: field("Owner", "slots", "[I"),
        value: IrExpr::NewArray {
            elem: lazarus_ir::ArrayElemType::Int,
            length: Box::new(IrExpr::Local(
                LocalVar {
                    slot: 1,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            )),
        },
    };
    let owner = method("Owner", "<init>", "(I)V", vec![set_slots], None);
    let mut owner_class = class_for(&owner, &[]);
    owner_class
        .fields
        .push(field_info(field("Owner", "slots", "[I"), 0));
    let read = IrStmt::Expr(IrExpr::GetField {
        receiver: Box::new(IrExpr::This("SubOwner".into())),
        field: field("SubOwner", "slots", "[I"),
        ty: IrType::Array(Box::new(lazarus_ir::ArrayElemType::Int)),
    });
    let finalize = method("SubOwner", "finalize", "()V", vec![read], None);
    let mut subclass = class_for(&finalize, &[]);
    subclass.super_class = Some("Owner".into());
    let facts = field_facts(&[owner_class, subclass], &[vec![owner], vec![finalize]]);
    let key = ("Owner".into(), "slots".into(), "[I".into());
    assert!(facts.readonly.contains(&key));
    assert!(!facts.ctor_assigned.contains(&key));
}

#[test]
fn native_fields_omit_only_unobservable_defaults_and_respect_volatile_and_reflection() {
    let event_type = field("Event", "eventType", "I");
    let progress = field("Event", "progress", "I");
    let writes = [&event_type, &progress]
        .into_iter()
        .map(|field| IrStmt::PutField {
            receiver: IrExpr::This("Event".into()),
            field: field.clone(),
            value: IrExpr::Local(
                LocalVar {
                    slot: 1,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            ),
        })
        .collect();
    let ctor = method("Event", "<init>", "(I)V", writes, None);
    let mut class = class_for(&ctor, &[]);
    class.fields = vec![
        field_info(event_type, 0),
        field_info(progress, AccessFlags::VOLATILE_OR_BRIDGE),
        field_info(field("Event", "nativeOutput", "I"), 0),
    ];
    let classes = [class];
    let methods = [vec![ctor]];
    let constructors = [("Event".into(), "(I)V".into())].into();
    let native = ["Event".into()].into();
    let facts = |reflected| {
        find_field_facts(
            &classes,
            &methods,
            &constructors,
            &Default::default(),
            &native,
            reflected,
            &Default::default(),
        )
    };
    let unreflected = Default::default();
    let client = facts(&unreflected);
    assert_eq!(
        client.readonly,
        [("Event".into(), "eventType".into(), "I".into())].into()
    );
    assert_eq!(client.ctor_assigned, client.readonly);
    let reflected = facts(&native);
    assert!(reflected.readonly.is_empty());
    assert!(reflected.ctor_assigned.is_empty());
}

#[test]
fn reflected_client_static_arrays_stay_readonly_with_known_lengths() {
    let scratch = field("ScriptArray", "sortScratch", "[I");
    let mut class = class_for(&method("ScriptArray", "<init>", "()V", vec![], None), &[]);
    class.fields = vec![field_info(scratch.clone(), AccessFlags::STATIC)];
    let key = ("ScriptArray".into(), "sortScratch".into(), "[I".into());
    let mut inits = std::collections::HashMap::new();
    inits.insert(
        key.clone(),
        IrExpr::NewArray {
            elem: lazarus_ir::ArrayElemType::Int,
            length: Box::new(IrExpr::IntConst(5000)),
        },
    );
    let reflected = ["ScriptArray".into()].into();
    let facts = find_field_facts(
        &[class],
        &[vec![]],
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &reflected,
        &inits,
    );
    assert!(facts.readonly.contains(&key));
    assert_eq!(facts.array_lengths.get(&key), Some(&5000));
}

#[test]
fn hoisted_instance_inits_overwritten_in_ctor_are_dropped_and_ignore_dead_array_lengths() {
    let flag = field("Widget", "enabled", "Z");
    let keep = field("Widget", "kept", "Z");
    let flags = field("Widget", "flags", "[I");
    let ctor = method(
        "Widget",
        "<init>",
        "(Z)V",
        vec![
            IrStmt::PutField {
                receiver: IrExpr::This("Widget".into()),
                field: flag.clone(),
                value: IrExpr::Local(
                    LocalVar {
                        slot: 1,
                        bucket: TypeBucket::Int,
                    },
                    IrType::Int,
                ),
            },
            IrStmt::PutField {
                receiver: IrExpr::This("Widget".into()),
                field: flags.clone(),
                value: IrExpr::NewArray {
                    elem: lazarus_ir::ArrayElemType::Int,
                    length: Box::new(IrExpr::IntConst(8)),
                },
            },
        ],
        None,
    );
    let mut class = class_for(&ctor, &[]);
    class.fields = vec![
        field_info(flag.clone(), 0),
        field_info(keep.clone(), 0),
        field_info(flags.clone(), 0),
    ];

    let flag_key = ("Widget".into(), "enabled".into(), "Z".into());
    let keep_key = ("Widget".into(), "kept".into(), "Z".into());
    let flags_key = ("Widget".into(), "flags".into(), "[I".into());
    let mut hoisted = std::collections::HashMap::new();
    hoisted.insert(flag_key.clone(), IrExpr::IntConst(1));
    hoisted.insert(keep_key.clone(), IrExpr::IntConst(1));
    hoisted.insert(
        flags_key.clone(),
        IrExpr::NewArray {
            elem: lazarus_ir::ArrayElemType::Int,
            length: Box::new(IrExpr::IntConst(3)),
        },
    );

    let constructors = [("Widget".into(), "(Z)V".into())].into();
    let facts = find_field_facts(
        &[class],
        &[vec![ctor]],
        &constructors,
        &Default::default(),
        &Default::default(),
        &Default::default(),
        &hoisted,
    );
    super::drop_overwritten_field_inits(&mut hoisted, &facts);

    assert!(facts.ctor_assigned.contains(&flag_key));
    assert!(facts.ctor_assigned.contains(&flags_key));
    assert!(!facts.ctor_assigned.contains(&keep_key));
    assert!(!hoisted.contains_key(&flag_key));
    assert!(!hoisted.contains_key(&flags_key));
    assert!(hoisted.contains_key(&keep_key));
    // Dead hoisted `new int[3]` must not mask the constructor's `new int[8]`.
    assert_eq!(facts.array_lengths.get(&flags_key), Some(&8));
}
