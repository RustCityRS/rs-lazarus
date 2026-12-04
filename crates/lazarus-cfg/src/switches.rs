use lazarus_ir::{CmpOp, IrCondition, IrExpr, IrStmt, IrType};

use super::StructuredStmt;

/// Each arm already contains the complete path from its target to the merge, including
/// fallthrough. Config decoders read most naturally in opcode order. Other large dispatch
/// tables stay as switches to avoid long comparison chains.
pub(super) fn append(
    out: &mut Vec<StructuredStmt>,
    selector: &IrExpr,
    mut cases: Vec<(Vec<i32>, Vec<StructuredStmt>)>,
    default: Vec<StructuredStmt>,
    config_opcode: bool,
    alloc_temp: impl FnOnce() -> Option<u32>,
) -> Option<()> {
    const MAX_IF_KEYS: usize = 3;
    let key_count = cases.iter().map(|(keys, _)| keys.len()).sum::<usize>();
    if !config_opcode && key_count > MAX_IF_KEYS {
        out.push(StructuredStmt::Switch {
            expr: selector.clone(),
            cases,
            default,
        });
        return Some(());
    }

    let stable = matches!(
        selector,
        IrExpr::Local(..) | IrExpr::Temp(..) | IrExpr::StackReg(..) | IrExpr::IntConst(_)
    );
    if cases.is_empty() {
        if !stable {
            out.push(StructuredStmt::Ir(IrStmt::Expr(selector.clone())));
        }
        out.extend(default);
        return Some(());
    }

    let value = if key_count > 1 && !stable {
        let id = alloc_temp()?;
        out.push(StructuredStmt::Ir(IrStmt::AssignTemp {
            id,
            ty: IrType::Int,
            value: selector.clone(),
        }));
        IrExpr::Temp(id, IrType::Int)
    } else {
        selector.clone()
    };

    for (keys, _) in &mut cases {
        keys.sort_unstable();
    }
    if config_opcode {
        cases.sort_unstable_by_key(|(keys, _)| keys.first().copied());
    }

    let mut tail = default;
    for (keys, body) in cases.into_iter().rev() {
        let cond = key_condition(&value, &keys)?;
        let arm = if body.is_empty() && !tail.is_empty() {
            StructuredStmt::If {
                cond: cond.invert(),
                then_body: tail,
                else_body: vec![],
            }
        } else {
            StructuredStmt::If {
                cond,
                then_body: body,
                else_body: tail,
            }
        };
        tail = vec![arm];
    }
    out.extend(tail);
    Some(())
}

/// Test the sorted keys that share this arm. A run of three or more takes two comparisons.
fn key_condition(value: &IrExpr, keys: &[i32]) -> Option<IrCondition> {
    let compare = |op, key| IrCondition::IntCmp {
        op,
        lhs: value.clone(),
        rhs: IrExpr::IntConst(key),
    };
    keys.chunk_by(|a, b| a.checked_add(1) == Some(*b))
        .map(|run| match *run {
            [key] => compare(CmpOp::Eq, key),
            [a, b] => IrCondition::Or(
                Box::new(compare(CmpOp::Eq, a)),
                Box::new(compare(CmpOp::Eq, b)),
            ),
            [first, .., last] => IrCondition::And(
                Box::new(compare(CmpOp::Ge, first)),
                Box::new(compare(CmpOp::Le, last)),
            ),
            [] => unreachable!("chunk_by yields nonempty runs"),
        })
        .reduce(|a, b| IrCondition::Or(Box::new(a), Box::new(b)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_ir::{LocalVar, TypeBucket};

    fn next_key() -> IrExpr {
        IrExpr::PostIncLocal {
            var: LocalVar {
                slot: 0,
                bucket: TypeBucket::Int,
            },
            delta: 1,
        }
    }

    fn equals(value: &IrExpr, key: i32) -> IrCondition {
        IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: value.clone(),
            rhs: IrExpr::IntConst(key),
        }
    }

    #[test]
    fn three_keys_share_one_evaluation_across_groups() {
        let mut out = Vec::new();
        let selector = next_key();
        let cases = vec![
            (vec![i32::MIN, -1], vec![StructuredStmt::BreakLabel(3)]),
            (vec![i32::MAX], vec![StructuredStmt::Continue]),
        ];
        let default = vec![StructuredStmt::Return(None)];
        append(
            &mut out,
            &selector,
            cases.clone(),
            default.clone(),
            false,
            || Some(7),
        )
        .unwrap();

        let assigned = IrExpr::Temp(7, IrType::Int);
        let group = IrCondition::Or(
            Box::new(equals(&assigned, i32::MIN)),
            Box::new(equals(&assigned, -1)),
        );
        assert_eq!(
            out,
            [
                StructuredStmt::Ir(IrStmt::AssignTemp {
                    id: 7,
                    ty: IrType::Int,
                    value: selector
                }),
                StructuredStmt::If {
                    cond: group,
                    then_body: cases[0].1.clone(),
                    else_body: vec![StructuredStmt::If {
                        cond: equals(&assigned, i32::MAX),
                        then_body: cases[1].1.clone(),
                        else_body: default,
                    }],
                },
            ]
        );
    }

    #[test]
    fn default_only_still_evaluates_effectful_selector() {
        let mut out = Vec::new();
        append(
            &mut out,
            &next_key(),
            vec![],
            vec![StructuredStmt::Continue],
            false,
            || None,
        )
        .unwrap();
        assert_eq!(
            out,
            [
                StructuredStmt::Ir(IrStmt::Expr(next_key())),
                StructuredStmt::Continue
            ]
        );
    }

    #[test]
    fn an_empty_case_skips_the_default() {
        let mut out = Vec::new();
        let selector = next_key();
        append(
            &mut out,
            &selector,
            vec![(vec![1], vec![])],
            vec![StructuredStmt::Break],
            false,
            || None,
        )
        .unwrap();
        assert_eq!(
            out,
            [StructuredStmt::If {
                cond: equals(&selector, 1).invert(),
                then_body: vec![StructuredStmt::Break],
                else_body: vec![],
            }]
        );
    }

    #[test]
    fn four_keys_keep_the_switch_even_with_a_shared_arm() {
        let mut out = Vec::new();
        let cases = vec![(vec![1, 2, 3, 4], vec![StructuredStmt::Break])];
        let default = vec![StructuredStmt::Return(None)];
        append(
            &mut out,
            &next_key(),
            cases.clone(),
            default.clone(),
            false,
            || None,
        )
        .unwrap();
        assert_eq!(
            out,
            [StructuredStmt::Switch {
                expr: next_key(),
                cases,
                default
            }]
        );
    }

    #[test]
    fn config_decoder_orders_twenty_distinct_opcodes_by_signed_value() {
        let selector = IrExpr::Temp(1, IrType::Int);
        let cases = (-10..10)
            .rev()
            .map(|key| {
                (
                    vec![key],
                    vec![StructuredStmt::Return(Some(IrExpr::IntConst(key)))],
                )
            })
            .collect();
        let default = vec![StructuredStmt::Return(None)];
        let mut out = Vec::new();
        append(&mut out, &selector, cases, default.clone(), true, || None).unwrap();
        let mut tail = out.as_slice();
        for key in -10..10 {
            let [
                StructuredStmt::If {
                    cond,
                    then_body,
                    else_body,
                },
            ] = tail
            else {
                panic!("expected a condition for opcode {key}");
            };
            assert_eq!(*cond, equals(&selector, key));
            assert_eq!(
                then_body,
                &[StructuredStmt::Return(Some(IrExpr::IntConst(key)))]
            );
            tail = else_body;
        }
        assert_eq!(tail, default);
    }

    #[test]
    fn shared_arm_keeps_gaps_between_inclusive_ranges_at_signed_limits() {
        let selector = IrExpr::Temp(1, IrType::Int);
        let cases = vec![(
            vec![
                i32::MAX,
                i32::MIN + 1,
                3,
                i32::MIN,
                i32::MAX - 2,
                -1,
                i32::MAX - 1,
                i32::MIN + 2,
                2,
            ],
            vec![StructuredStmt::Return(None)],
        )];
        let mut out = Vec::new();
        append(&mut out, &selector, cases, vec![], true, || None).unwrap();
        let [StructuredStmt::If { cond, .. }] = out.as_slice() else {
            panic!("expected one condition for the shared arm");
        };
        let range = |low, high| {
            IrCondition::And(
                Box::new(IrCondition::IntCmp {
                    op: CmpOp::Ge,
                    lhs: selector.clone(),
                    rhs: IrExpr::IntConst(low),
                }),
                Box::new(IrCondition::IntCmp {
                    op: CmpOp::Le,
                    lhs: selector.clone(),
                    rhs: IrExpr::IntConst(high),
                }),
            )
        };
        let either = |a, b| IrCondition::Or(Box::new(a), Box::new(b));
        let expected = [
            range(i32::MIN, i32::MIN + 2),
            equals(&selector, -1),
            either(equals(&selector, 2), equals(&selector, 3)),
            range(i32::MAX - 2, i32::MAX),
        ]
        .into_iter()
        .reduce(either)
        .unwrap();
        assert_eq!(*cond, expected);
    }
}
