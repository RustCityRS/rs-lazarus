//! Repair toolkit clip setters that zero an overflowing scissor edge or bound Y by width.
//! The native scissor call identifies the fields. The setter's full-window check identifies
//! the width and height, regardless of the client's class, member names or bytecode layout.

use std::collections::HashMap;

use lazarus_classfile::{ClassFile, ConstantPoolEntry, MemberRef};

use crate::temps::stmt_exprs;
use crate::{BinOp, ClassHierarchy, CmpOp, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator};

fn scissor_edges(expr: &IrExpr) -> Option<[&MemberRef; 2]> {
    let IrExpr::Invoke { method, args, .. } = expr else {
        return None;
    };
    if method.owner != "jagdx/IDirect3DDevice" || method.name != "SetScissorRect" {
        return None;
    }
    match args.as_slice() {
        [
            ..,
            IrExpr::GetField { field: right, .. },
            IrExpr::GetField { field: bottom, .. },
        ] => Some([right, bottom]),
        _ => None,
    }
}

fn is_coordinate(expr: &IrExpr, slot: u16) -> bool {
    matches!(expr, IrExpr::Local(local, _) if local.slot == slot)
}

/// The full-window test compares right/bottom to the last pixel on each axis.
fn window_extent(cond: &IrCondition, slot: u16) -> Option<&IrExpr> {
    match cond {
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            window_extent(a, slot).or_else(|| window_extent(b, slot))
        }
        IrCondition::IntCmp { op, lhs, rhs } => {
            let last_pixel = if matches!(op, CmpOp::Ge | CmpOp::Lt) && is_coordinate(lhs, slot) {
                rhs
            } else if matches!(op, CmpOp::Le | CmpOp::Gt) && is_coordinate(rhs, slot) {
                lhs
            } else {
                return None;
            };
            let IrExpr::BinOp { op, lhs, rhs, .. } = last_pixel else {
                return None;
            };
            let extent = match (op, lhs.as_ref(), rhs.as_ref()) {
                (BinOp::ISub, size, IrExpr::IntConst(1))
                | (BinOp::IAdd, size, IrExpr::IntConst(-1))
                | (BinOp::IAdd, IrExpr::IntConst(-1), size) => size,
                _ => return None,
            };
            match extent {
                IrExpr::GetField { receiver, .. } if matches!(**receiver, IrExpr::This(_)) => {
                    Some(extent)
                }
                IrExpr::Local(..) => Some(extent),
                _ => None,
            }
        }
        _ => None,
    }
}

fn clamp_edge(value: &mut IrExpr, slot: u16, width: &IrExpr, extent: &IrExpr) -> bool {
    let IrExpr::Ternary {
        cond,
        then_expr,
        else_expr,
        ..
    } = value
    else {
        return false;
    };
    let IrCondition::IntCmp { op, lhs, rhs } = &**cond else {
        return false;
    };
    let (coordinate, limit, overflow_when_true) = match op {
        CmpOp::Gt => (lhs, rhs, true),
        CmpOp::Le => (lhs, rhs, false),
        CmpOp::Lt => (rhs, lhs, true),
        CmpOp::Ge => (rhs, lhs, false),
        _ => return false,
    };
    let (overflow, in_bounds) = if overflow_when_true {
        (then_expr, else_expr)
    } else {
        (else_expr, then_expr)
    };
    if !is_coordinate(coordinate, slot)
        || **in_bounds != *coordinate
        || (limit != width && limit != extent)
        || (**overflow != IrExpr::IntConst(0) && **overflow != *limit)
        || (limit == extent && **overflow == *extent)
    {
        return false;
    }
    // Reuse a simple inclusive comparison for both bytecode branch orders.
    *value = IrExpr::Ternary {
        cond: Box::new(IrCondition::IntCmp {
            op: CmpOp::Le,
            lhs: coordinate.clone(),
            rhs: extent.clone(),
        }),
        then_expr: Box::new(coordinate.clone()),
        else_expr: Box::new(extent.clone()),
        ty: coordinate.ty(),
    };
    true
}

/// Clamp the two exclusive upper edges to their corresponding extents, leaving empty clips empty.
pub fn clamp_scissor_bounds(
    classes: &[ClassFile],
    methods: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) -> usize {
    let mut edges = HashMap::new();
    for (class, methods) in classes.iter().zip(methods.iter()) {
        if !class
            .constant_pool
            .entries
            .iter()
            .any(|entry| matches!(entry, ConstantPoolEntry::Utf8(name) if name == "SetScissorRect"))
        {
            continue;
        }
        for fields in methods
            .iter()
            .flat_map(|m| &m.blocks)
            .flat_map(|b| &b.stmts)
            .flat_map(stmt_exprs)
            .filter_map(scissor_edges)
        {
            for (axis, field) in fields.into_iter().enumerate() {
                edges.insert(
                    (hierarchy.field_owner(field).to_owned(), field.name.clone()),
                    axis,
                );
            }
        }
    }
    if edges.is_empty() {
        return 0;
    }
    let mut repaired = 0;
    for method in methods
        .iter_mut()
        .flatten()
        .filter(|m| !m.is_static && m.descriptor == "(IIII)V")
    {
        let slots = [method.params[2].slot, method.params[3].slot];
        let [Some(width), Some(height)] = slots.map(|slot| {
            method.blocks.iter().find_map(|block| {
                let IrTerminator::CondBranch { cond, .. } = &block.terminator else {
                    return None;
                };
                window_extent(cond, slot).cloned()
            })
        }) else {
            continue;
        };
        for stmt in method.blocks.iter_mut().flat_map(|b| &mut b.stmts) {
            let IrStmt::PutField { field, value, .. } = stmt else {
                continue;
            };
            if let Some(&axis) =
                edges.get(&(hierarchy.field_owner(field).to_owned(), field.name.clone()))
            {
                let extent = if axis == 0 { &width } else { &height };
                repaired += usize::from(clamp_edge(value, slots[axis], &width, extent));
            }
        }
    }
    repaired
}
