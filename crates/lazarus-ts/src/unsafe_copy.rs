//! Recognize the counted sun.misc.Unsafe.putFloat loop used for Direct3D shader constants.

use lazarus_cfg::StructuredStmt;
use lazarus_ir::{
    ArrayElemType, BinOp, CmpOp, InvokeKind, IrCondition, IrExpr, IrStmt, LocalVar, UnOp,
};

pub(crate) struct FloatCopy<'a> {
    pub index: LocalVar,
    pub source: &'a IrExpr,
    pub receiver: &'a IrExpr,
    pub address: &'a IrExpr,
}

/// Reads the loop may hoist. A native float store cannot change a Java field or reference array.
/// Exclude class initializers, calls, side effects and references to the induction variable.
fn invariant(expr: &IrExpr, index: LocalVar) -> bool {
    match expr {
        IrExpr::This(_) | IrExpr::Temp(..) | IrExpr::IntConst(_) | IrExpr::LongConst(_) => true,
        IrExpr::Local(local, _) => *local != index,
        IrExpr::GetField { receiver, .. } => invariant(receiver, index),
        IrExpr::ArrayLoad {
            elem: ArrayElemType::Ref(_) | ArrayElemType::Array(_),
            array,
            index: at,
        } => invariant(array, index) && invariant(at, index),
        _ => false,
    }
}

/// Match exactly `for (int i = 0; i < src.length; i++) unsafe.putFloat(base + (long)(i * 4), src[i])`.
pub(crate) fn float_copy(stmt: &StructuredStmt) -> Option<FloatCopy<'_>> {
    let StructuredStmt::For {
        init: Some(init),
        cond:
            IrCondition::IntCmp {
                op: CmpOp::Lt,
                lhs: index,
                rhs: IrExpr::ArrayLength(source),
            },
        step: Some(step),
        body,
    } = stmt
    else {
        return None;
    };
    let IrStmt::AssignLocal {
        dst,
        value: IrExpr::IntConst(0),
    } = init.as_ref()
    else {
        return None;
    };
    let IrStmt::AssignLocal {
        dst: incremented,
        value:
            IrExpr::BinOp {
                op: BinOp::IAdd,
                lhs,
                rhs,
                ..
            },
    } = step.as_ref()
    else {
        return None;
    };
    if dst != incremented
        || !matches!(index, IrExpr::Local(i, _) if i == dst)
        || !index_and_constant(lhs, rhs, index, 1)
    {
        return None;
    }
    let [
        StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
            kind: InvokeKind::Virtual,
            method,
            receiver: Some(receiver),
            args,
            ..
        })),
    ] = body.as_slice()
    else {
        return None;
    };
    if method.owner != "sun/misc/Unsafe"
        || method.name != "putFloat"
        || method.descriptor != "(JF)V"
    {
        return None;
    }
    let [
        IrExpr::BinOp {
            op: BinOp::LAdd,
            lhs,
            rhs,
            ..
        },
        IrExpr::ArrayLoad {
            elem: ArrayElemType::Float,
            array,
            index: at,
        },
    ] = args.as_slice()
    else {
        return None;
    };
    if at.as_ref() != index
        || array != source
        || !invariant(source, *dst)
        || !invariant(receiver, *dst)
    {
        return None;
    }
    for (base, offset) in [(lhs, rhs), (rhs, lhs)] {
        if let IrExpr::UnOp {
            op: UnOp::I2L,
            operand,
            ..
        } = offset.as_ref()
            && let IrExpr::BinOp {
                op: BinOp::IMul,
                lhs,
                rhs,
                ..
            } = operand.as_ref()
            && index_and_constant(lhs, rhs, index, 4)
            && invariant(base, *dst)
        {
            return Some(FloatCopy {
                index: *dst,
                source,
                receiver,
                address: base,
            });
        }
    }
    None
}

/// Matches the operands of a commutative JVM instruction on the index and an integer constant.
fn index_and_constant(lhs: &IrExpr, rhs: &IrExpr, index: &IrExpr, n: i32) -> bool {
    (lhs == index && *rhs == IrExpr::IntConst(n)) || (rhs == index && *lhs == IrExpr::IntConst(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_cfg::structure_method;
    use lazarus_classfile::load_archive;
    use lazarus_ir::{ClassHierarchy, deobfuscate_method, lift_method};
    use std::path::Path;

    #[test]
    fn shader_uploads_match_only_the_complete_counted_store() {
        let jar = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/rs2/742/client.jar");
        let archive = load_archive(jar).unwrap();
        let hierarchy = ClassHierarchy::from_classes(&archive.classes);
        let names = archive
            .classes
            .iter()
            .map(|c| c.this_class.clone())
            .collect();
        let class = archive
            .classes
            .iter()
            .find(|c| c.this_class == "aaj")
            .unwrap();
        let method = class
            .methods
            .iter()
            .find(|m| m.name == "br" && m.descriptor == "()V")
            .unwrap();
        let mut ir = lift_method(class, method, &names, &hierarchy).unwrap();
        deobfuscate_method(
            &mut ir,
            &Default::default(),
            &Default::default(),
            &Default::default(),
            &hierarchy,
        );
        let mut stmts = structure_method(&ir);
        let mut found = 0;
        while let Some(mut stmt) = stmts.pop() {
            if float_copy(&stmt).is_some() {
                found += 1;
                let StructuredStmt::For { body, .. } = &mut stmt else {
                    unreachable!()
                };
                body.push(StructuredStmt::Continue);
                assert!(float_copy(&stmt).is_none());
            } else if let StructuredStmt::If {
                then_body,
                else_body,
                ..
            } = stmt
            {
                stmts.extend(then_body);
                stmts.extend(else_body);
            }
        }
        assert_eq!(found, 2);
    }
}
