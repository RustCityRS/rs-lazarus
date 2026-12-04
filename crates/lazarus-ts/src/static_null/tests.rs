use lazarus_cfg::StructuredStmt;
use lazarus_classfile::{AccessFlags, FieldInfo, MemberRef, parse_field_descriptor};
use lazarus_ir::{
    ArrayElemType, ClassHierarchy, CmpOp, IrCondition, IrExpr, IrStmt, IrType, LocalVar, TypeBucket,
};

use super::widened_writes;
use crate::array_fill::ArrayFills;
use crate::bounds::find_safe_accesses;
use crate::clinit_tests::{class_for, method};
use crate::fields::{FieldFacts, FieldKey};

fn array_field(owner: &str, name: &str) -> MemberRef {
    MemberRef {
        owner: owner.into(),
        name: name.into(),
        descriptor: "[I".into(),
        is_interface: false,
    }
}

fn array_type() -> IrType {
    IrType::Array(Box::new(ArrayElemType::Int))
}

fn load(field: MemberRef) -> IrExpr {
    let ty = IrType::from_field_type(&parse_field_descriptor(&field.descriptor).unwrap());
    IrExpr::GetStatic { field, ty }
}

fn clear_needs_cast(source: &MemberRef, uses: Vec<IrStmt>) -> bool {
    clear_needs_cast_with_field_length(source, uses, None)
}

fn field_key(field: &MemberRef) -> FieldKey {
    (
        field.owner.clone(),
        field.name.clone(),
        field.descriptor.clone(),
    )
}

fn clear_needs_cast_with_field_length(
    source: &MemberRef,
    uses: Vec<IrStmt>,
    field_length: Option<i32>,
) -> bool {
    let mut stmts = vec![IrStmt::PutStatic {
        field: source.clone(),
        value: IrExpr::Null,
    }];
    stmts.extend(uses);
    let ir = method("Sprite", "finish", "()V", stmts.clone(), None);
    let body: Vec<_> = stmts.into_iter().map(StructuredStmt::Ir).collect();
    let StructuredStmt::Ir(clear) = &body[0] else {
        unreachable!()
    };
    let lengths = field_length
        .into_iter()
        .map(|len| (field_key(source), len))
        .collect();
    let safe = find_safe_accesses(&body, "Sprite", &Default::default(), &lengths);
    widened_writes(
        &ir,
        &body,
        &safe,
        &|_| false,
        &|field| Some(field_key(field)),
        &|_| false,
    )
    .contains(&(clear as *const IrStmt))
}

#[test]
fn checked_primitive_load_accepts_a_nullable_array_but_its_index_can_dereference_one() {
    let source = array_field("Loader", "offsets");
    let element = |array, index| {
        IrStmt::Expr(IrExpr::ArrayLoad {
            elem: ArrayElemType::Int,
            array: Box::new(array),
            index: Box::new(index),
        })
    };
    let checked = element(load(source.clone()), IrExpr::IntConst(0));
    assert!(!clear_needs_cast(&source, vec![checked]));

    let length = IrExpr::ArrayLength(Box::new(load(source.clone())));
    let nested = element(load(array_field("Loader", "pixels")), length);
    assert!(clear_needs_cast(&source, vec![nested]));
}

#[test]
fn primitive_loads_and_stores_need_widening_when_emitted_as_raw_indexes() {
    for (descriptor, elem, value) in [
        ("[Z", ArrayElemType::Boolean, IrExpr::IntConst(1)),
        ("[B", ArrayElemType::Byte, IrExpr::IntConst(1)),
        ("[S", ArrayElemType::Short, IrExpr::IntConst(1)),
        ("[C", ArrayElemType::Char, IrExpr::IntConst(1)),
        ("[I", ArrayElemType::Int, IrExpr::IntConst(1)),
        ("[J", ArrayElemType::Long, IrExpr::LongConst(1)),
        ("[F", ArrayElemType::Float, IrExpr::FloatConst(1.0)),
        ("[D", ArrayElemType::Double, IrExpr::DoubleConst(1.0)),
    ] {
        let source = MemberRef {
            descriptor: descriptor.into(),
            ..array_field("Loader", "values")
        };
        let index = IrExpr::IntConst(0);
        let read = IrStmt::Expr(IrExpr::ArrayLoad {
            elem: elem.clone(),
            array: Box::new(load(source.clone())),
            index: Box::new(index.clone()),
        });
        let store = IrStmt::ArrayStore {
            elem: elem.clone(),
            array: load(source.clone()),
            index,
            value,
        };
        for stmt in [read, store] {
            assert!(
                !clear_needs_cast(&source, vec![stmt.clone()]),
                "{elem:?} {stmt:?}"
            );
            // Boolean arrays use normalization helpers even for a known in-bounds index.
            assert_eq!(
                clear_needs_cast_with_field_length(&source, vec![stmt.clone()], Some(1)),
                elem != ArrayElemType::Boolean,
                "{elem:?} {stmt:?}",
            );
        }
    }
}

#[test]
fn a_checked_store_still_observes_a_dereference_in_its_value() {
    let source = array_field("Loader", "offsets");
    let store = IrStmt::ArrayStore {
        elem: ArrayElemType::Int,
        array: load(source.clone()),
        index: IrExpr::IntConst(0),
        value: IrExpr::ArrayLength(Box::new(load(source.clone()))),
    };
    assert!(clear_needs_cast(&source, vec![store]));
}

#[test]
fn a_boolean_counted_loop_needs_widening_only_when_rewritten_to_fill() {
    let flags = MemberRef {
        descriptor: "[Z".into(),
        ..array_field("Loader", "flags")
    };
    let counter = LocalVar {
        slot: 1,
        bucket: TypeBucket::Int,
    };
    let index = IrExpr::Local(counter, IrType::Int);
    let clear = IrStmt::PutStatic {
        field: flags.clone(),
        value: IrExpr::Null,
    };
    let store = IrStmt::ArrayStore {
        elem: ArrayElemType::Boolean,
        array: load(flags.clone()),
        index: index.clone(),
        value: IrExpr::IntConst(1),
    };
    let ir = method(
        "Loader",
        "reset",
        "()V",
        vec![clear.clone(), store.clone()],
        None,
    );
    let body = [
        StructuredStmt::Ir(clear),
        StructuredStmt::For {
            init: Some(Box::new(IrStmt::AssignLocal {
                dst: counter,
                value: IrExpr::IntConst(0),
            })),
            cond: IrCondition::IntCmp {
                op: CmpOp::Lt,
                lhs: index,
                rhs: IrExpr::IntConst(4),
            },
            step: Some(Box::new(IrStmt::Expr(IrExpr::PostIncLocal {
                var: counter,
                delta: 1,
            }))),
            body: vec![StructuredStmt::Ir(store)],
        },
    ];
    let mut owner = class_for(&ir, &[]);
    owner.fields.push(FieldInfo {
        access_flags: AccessFlags(AccessFlags::STATIC),
        name: flags.name.clone(),
        descriptor: flags.descriptor.clone(),
        constant_value: None,
        signature: None,
    });
    let hierarchy = ClassHierarchy::from_classes(&[owner]);
    let lazy = Default::default();
    let non_null = Default::default();
    for length in [None, Some(4)] {
        let mut fields = FieldFacts::default();
        if let Some(n) = length {
            fields.array_lengths.insert(field_key(&flags), n);
        }
        let fills = ArrayFills::new(&ir, &fields, &non_null, &hierarchy, &lazy);
        let is_fill = |stmt: &StructuredStmt| fills.recognize(stmt).is_some();
        assert_eq!(is_fill(&body[1]), length.is_some());
        let safe = find_safe_accesses(&body, "Loader", &lazy, &fields.array_lengths);
        let widened = widened_writes(
            &ir,
            &body,
            &safe,
            &|_| false,
            &|field| Some(field_key(field)),
            &is_fill,
        );
        let StructuredStmt::Ir(clear) = &body[0] else {
            unreachable!()
        };
        assert_eq!(
            widened.contains(&(clear as *const IrStmt)),
            length.is_some()
        );
    }
}

#[test]
fn copying_to_a_nullable_field_only_needs_widening_if_the_copy_can_be_dereferenced() {
    let source = array_field("Loader", "palette");
    let copy = array_field("Sprite", "palette");
    let receiver = IrExpr::This("Sprite".into());
    let assign = IrStmt::PutField {
        receiver: receiver.clone(),
        field: copy.clone(),
        value: load(source.clone()),
    };
    assert!(!clear_needs_cast(&source, vec![assign.clone()]));

    let read_copy = IrExpr::GetField {
        receiver: Box::new(receiver),
        field: copy,
        ty: array_type(),
    };
    let length = IrStmt::Expr(IrExpr::Ternary {
        cond: Box::new(IrCondition::IsNull {
            is_null: false,
            expr: read_copy.clone(),
        }),
        then_expr: Box::new(IrExpr::ArrayLength(Box::new(read_copy))),
        else_expr: Box::new(IrExpr::IntConst(0)),
        ty: IrType::Int,
    });
    assert!(clear_needs_cast(&source, vec![assign, length]));
}
