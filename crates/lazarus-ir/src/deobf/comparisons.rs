use crate::types::{BinOp, IrCondition, IrExpr};

use super::flip_cmp;

fn is_literal(expr: &IrExpr) -> bool {
    matches!(
        expr,
        IrExpr::Null
            | IrExpr::StringConst(_)
            | IrExpr::IntConst(_)
            | IrExpr::LongConst(_)
            | IrExpr::FloatConst(_)
            | IrExpr::DoubleConst(_)
    )
}

/// Move a literal across the other operand without changing when that operand is evaluated.
pub(super) fn put_literal_on_right(cond: &mut IrCondition) -> bool {
    match cond {
        IrCondition::RefCmp { lhs, rhs, .. } if is_literal(lhs) && !is_literal(rhs) => {
            std::mem::swap(lhs, rhs);
            true
        }
        IrCondition::IntCmp { op, lhs, rhs } => {
            let swapped = is_literal(lhs) && !is_literal(rhs);
            if swapped {
                std::mem::swap(lhs, rhs);
                *op = flip_cmp(*op);
            }
            // JVM long and floating-point comparisons produce -1, 0, or 1 before branching.
            if matches!(rhs, IrExpr::IntConst(0))
                && let IrExpr::BinOp {
                    op: cmp,
                    lhs: a,
                    rhs: b,
                    ..
                } = lhs
                && is_literal(a)
                && !is_literal(b)
            {
                // Swapping operands negates the compare result, including its result for NaN.
                *cmp = match cmp {
                    BinOp::LCmp => BinOp::LCmp,
                    BinOp::FCmpL => BinOp::FCmpG,
                    BinOp::FCmpG => BinOp::FCmpL,
                    BinOp::DCmpL => BinOp::DCmpG,
                    BinOp::DCmpG => BinOp::DCmpL,
                    _ => return swapped,
                };
                std::mem::swap(a, b);
                *op = flip_cmp(*op);
                return true;
            }
            swapped
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deobf::simplify_int_cond;
    use crate::types::{CmpOp, IrType, LocalVar, TypeBucket};

    #[test]
    fn orders_reference_literals_in_compound_conditions() {
        let arg = IrExpr::Local(
            LocalVar {
                slot: 0,
                bucket: TypeBucket::Ref,
            },
            IrType::Ref("java/lang/String".into()),
        );
        let compare = |eq, lhs, rhs| Box::new(IrCondition::RefCmp { eq, lhs, rhs });
        let string = IrExpr::StringConst("ready".into());
        let mut cond = IrCondition::And(
            compare(false, IrExpr::Null, arg.clone()),
            compare(true, string.clone(), arg.clone()),
        );
        assert!(simplify_int_cond(&mut cond));
        assert_eq!(
            cond,
            IrCondition::And(
                compare(false, arg.clone(), IrExpr::Null),
                compare(true, arg, string),
            )
        );
        assert!(!simplify_int_cond(&mut cond));
    }

    #[test]
    fn numeric_comparisons_keep_their_direction_and_nan_behavior() {
        for (cmp, reversed, literal, ty) in [
            (BinOp::LCmp, BinOp::LCmp, IrExpr::LongConst(7), IrType::Long),
            (
                BinOp::FCmpL,
                BinOp::FCmpG,
                IrExpr::FloatConst(7.0),
                IrType::Float,
            ),
            (
                BinOp::FCmpG,
                BinOp::FCmpL,
                IrExpr::FloatConst(7.0),
                IrType::Float,
            ),
            (
                BinOp::DCmpL,
                BinOp::DCmpG,
                IrExpr::DoubleConst(7.0),
                IrType::Double,
            ),
            (
                BinOp::DCmpG,
                BinOp::DCmpL,
                IrExpr::DoubleConst(7.0),
                IrType::Double,
            ),
        ] {
            let var = IrExpr::Temp(0, ty);
            let compare = |op, lhs, rhs| IrExpr::BinOp {
                op,
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
                ty: IrType::Int,
            };
            let mut cond = IrCondition::IntCmp {
                op: CmpOp::Le,
                lhs: compare(cmp, literal.clone(), var.clone()),
                rhs: IrExpr::IntConst(0),
            };
            assert!(simplify_int_cond(&mut cond));
            assert_eq!(
                cond,
                IrCondition::IntCmp {
                    op: CmpOp::Ge,
                    lhs: compare(reversed, var, literal),
                    rhs: IrExpr::IntConst(0),
                }
            );
            assert!(!simplify_int_cond(&mut cond));
        }
    }
}
