use lazarus_ir::{BinOp, IrExpr};

use crate::{Result, format_int_mask, wrap_operand};

/// JVM int addition and subtraction wrap modulo 2^32. Keep the operand evaluation order
/// and defer the wrap until the sum is observed as a signed int.
pub(super) fn emit(
    expr: &IrExpr,
    needs_signed_result: bool,
    mut emit_operand: impl FnMut(&IrExpr) -> Result<String>,
) -> Result<String> {
    let mut terms = Vec::new();
    collect_terms(expr, false, &mut terms);

    // Non-overlapping fields can be packed with OR: their addition cannot carry into another bit.
    let mut occupied = 0;
    let packed = terms.iter().all(|&(term, subtract)| {
        if subtract {
            return false;
        }
        let bits = possible_bits(term);
        let disjoint = occupied & bits == 0;
        occupied |= bits;
        disjoint
    });

    let mut sum = String::new();
    for (index, (term, subtract)) in terms.into_iter().enumerate() {
        if index != 0 {
            // Even synthetic trees must keep every partial sum exact in a JS Number. Allow
            // room for a previous signed int32 partial sum as well as the new int32 terms.
            const MAX_TERMS_BETWEEN_WRAPS: usize = (1 << 22) - 1;
            if index.is_multiple_of(MAX_TERMS_BETWEEN_WRAPS) {
                sum = format!("(({sum}) | 0)");
            }
            sum.push_str(if packed {
                " | "
            } else if subtract {
                " - "
            } else {
                " + "
            });
        }
        if packed && let IrExpr::IntConst(mask) = term {
            sum.push_str(&format_int_mask(*mask));
        } else {
            sum.push_str(&wrap_operand(&emit_operand(term)?));
        }
    }
    if needs_signed_result && !packed {
        Ok(format!("(({sum}) | 0)"))
    } else {
        Ok(format!("({sum})"))
    }
}

fn collect_terms<'a>(expr: &'a IrExpr, subtract: bool, terms: &mut Vec<(&'a IrExpr, bool)>) {
    match expr {
        IrExpr::BinOp {
            op: op @ (BinOp::IAdd | BinOp::ISub),
            lhs,
            rhs,
            ..
        } => {
            collect_terms(lhs, subtract, terms);
            collect_terms(rhs, subtract ^ (*op == BinOp::ISub), terms);
        }
        _ => terms.push((expr, subtract)),
    }
}

/// A superset of the bits that may be set, using the JVM's five-bit shift distance.
fn possible_bits(expr: &IrExpr) -> u32 {
    match expr {
        IrExpr::IntConst(value) => *value as u32,
        IrExpr::BinOp { op, lhs, rhs, .. } => match (op, rhs.as_ref()) {
            (BinOp::IAnd, _) => possible_bits(lhs) & possible_bits(rhs),
            (BinOp::IOr | BinOp::IXor, _) => possible_bits(lhs) | possible_bits(rhs),
            (BinOp::IShl, IrExpr::IntConst(n)) => possible_bits(lhs).wrapping_shl(*n as u32),
            (BinOp::IUShr, IrExpr::IntConst(n)) => possible_bits(lhs).wrapping_shr(*n as u32),
            _ => u32::MAX,
        },
        _ => u32::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_ir::IrType;

    fn temp(id: u32) -> IrExpr {
        IrExpr::Temp(id, IrType::Int)
    }

    fn binary(op: BinOp, lhs: IrExpr, rhs: IrExpr) -> IrExpr {
        IrExpr::BinOp {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            ty: IrType::Int,
        }
    }

    #[test]
    fn nested_subtraction_keeps_operand_order_and_wraps_at_the_consumer() {
        // a - ((b + c) - d)
        let rhs = binary(BinOp::ISub, binary(BinOp::IAdd, temp(1), temp(2)), temp(3));
        let expr = binary(BinOp::ISub, temp(0), rhs);
        let read = |e: &IrExpr| match e {
            IrExpr::Temp(id, _) => Ok(format!("read({id})")),
            _ => panic!("unexpected term {e:?}"),
        };
        let sum = "(read(0) - read(1) - read(2) + read(3))";
        assert_eq!(emit(&expr, false, read).unwrap(), sum);
        assert_eq!(emit(&expr, true, read).unwrap(), format!("({sum} | 0)"));
    }

    #[test]
    fn packed_bytes_include_the_sign_bit_and_the_jvm_masks_shift_distances() {
        let byte = |shift| {
            let masked = binary(BinOp::IAnd, temp(0), IrExpr::IntConst(255));
            binary(BinOp::IShl, masked, IrExpr::IntConst(shift))
        };
        let packed = binary(
            BinOp::IAdd,
            byte(-8),
            binary(BinOp::IAdd, byte(40), byte(0)),
        );
        assert_eq!(
            emit(&packed, true, |_| Ok("read()".into())).unwrap(),
            "(read() | read() | read())"
        );
        let overlapping = binary(BinOp::IAdd, byte(32), byte(4));
        assert_eq!(
            emit(&overlapping, true, |_| Ok("read()".into())).unwrap(),
            "((read() + read()) | 0)"
        );
    }

    #[test]
    fn division_observes_the_signed_intermediate_result() {
        let difference = binary(BinOp::ISub, temp(1), temp(2));
        let division = binary(BinOp::IDiv, difference, IrExpr::IntConst(4));
        let expr = binary(BinOp::IAdd, temp(0), division.clone());
        let result = emit(&expr, true, |term| {
            if term == &division {
                Ok("divide()".into())
            } else {
                assert_eq!(term, &temp(0));
                Ok("first()".into())
            }
        });
        assert_eq!(result.unwrap(), "((first() + divide()) | 0)");
    }
}
