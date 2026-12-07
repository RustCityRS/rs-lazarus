//! `long` locals that only hold native addresses for `sun.misc.Unsafe`, emitted as JS numbers.
//!
//! A Java `long` is a BigInt in the generated code. 742's Direct3D toolkit fills its vertex buffers
//! with `unsafe.putFloat(address, v); address += 4;`, and V8 allocates a BigInt for every address
//! that reaches `Number()` in the runtime's `Unsafe`, about 20 times the cost of the store. Native
//! addresses stay far below 2^53, where a number holds them exactly and the 64-bit wraparound Java
//! would apply cannot occur.

use std::collections::{HashMap, HashSet};

use lazarus_cfg::StructuredStmt;
use lazarus_ir::{BinOp, IrCondition, IrExpr, IrStmt, LocalVar, TypeBucket, UnOp};

use crate::bounds::{Node, walk_block};

/// `sun.misc.Unsafe` accessors whose first argument is an absolute address.
pub(crate) fn is_address_call(owner: &str, name: &str, descriptor: &str) -> bool {
    owner == "sun/misc/Unsafe"
        && (name.starts_with("put") || name.starts_with("get"))
        && descriptor.starts_with("(J")
}

/// A `long` added to an address: a constant or a widened `int`.
pub(crate) fn is_offset(expr: &IrExpr) -> bool {
    matches!(
        expr,
        IrExpr::LongConst(_) | IrExpr::UnOp { op: UnOp::I2L, .. }
    )
}

/// `local + k`, `k + local` or `local - k`: the update an address local may make to itself.
/// Returns whether it subtracts, and the offset.
pub(crate) fn step(local: LocalVar, value: &IrExpr) -> Option<(bool, &IrExpr)> {
    let IrExpr::BinOp { op, lhs, rhs, .. } = value else {
        return None;
    };
    let is_local = |e: &IrExpr| matches!(e, IrExpr::Local(l, _) if *l == local);
    match op {
        BinOp::LAdd if is_local(lhs) && is_offset(rhs) => Some((false, rhs)),
        BinOp::LAdd if is_local(rhs) && is_offset(lhs) => Some((false, lhs)),
        BinOp::LSub if is_local(lhs) && is_offset(rhs) => Some((true, rhs)),
        _ => None,
    }
}

/// The `lcmp` of a condition `lcmp(a, b) <op> 0`, which emit_cond writes as `a <op> b`.
fn condition_compares(c: &IrCondition, out: &mut HashSet<*const IrExpr>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } => {
            for (cmp, zero) in [(lhs, rhs), (rhs, lhs)] {
                if matches!(
                    cmp,
                    IrExpr::BinOp {
                        op: BinOp::LCmp,
                        ..
                    }
                ) && matches!(zero, IrExpr::IntConst(0))
                {
                    out.insert(cmp as *const IrExpr);
                }
            }
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            condition_compares(a, out);
            condition_compares(b, out);
        }
        IrCondition::RefCmp { .. } | IrCondition::IsNull { .. } => {}
    }
}

/// The conditions of statements (those of conditional expressions are found by the walk).
fn statement_compares(body: &[StructuredStmt], out: &mut HashSet<*const IrExpr>) {
    for s in body {
        match s {
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                condition_compares(cond, out);
                statement_compares(then_body, out);
                statement_compares(else_body, out);
            }
            StructuredStmt::While { cond, body }
            | StructuredStmt::DoWhile { body, cond }
            | StructuredStmt::For { cond, body, .. } => {
                condition_compares(cond, out);
                statement_compares(body, out);
            }
            StructuredStmt::Loop { body } | StructuredStmt::Block(body) => {
                statement_compares(body, out)
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    statement_compares(b, out);
                }
                statement_compares(default, out);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                statement_compares(try_body, out);
                for c in catches {
                    statement_compares(&c.body, out);
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                statement_compares(std::slice::from_ref(body.as_ref()), out)
            }
            StructuredStmt::ReturnBool(c) => condition_compares(c, out),
            _ => {}
        }
    }
}

/// `local <op> constant` in a condition: a null test of a mapped address, compared as numbers.
fn compared_local(expr: &IrExpr) -> Option<LocalVar> {
    let IrExpr::BinOp {
        op: BinOp::LCmp,
        lhs,
        rhs,
        ..
    } = expr
    else {
        return None;
    };
    match (lhs.as_ref(), rhs.as_ref()) {
        (IrExpr::Local(l, _), IrExpr::LongConst(_))
        | (IrExpr::LongConst(_), IrExpr::Local(l, _)) => Some(*l),
        _ => None,
    }
}

/// The `long` locals of a method body read only as the address of an `Unsafe` access, by their
/// own `step` updates and in comparisons with constants. Their other assignments convert once
/// with `Number()`. Parameters arrive as BigInts and keep them.
pub(crate) fn find(body: &[StructuredStmt], params: &HashSet<LocalVar>) -> HashSet<LocalVar> {
    let mut reads: HashMap<LocalVar, usize> = HashMap::new();
    let mut allowed: HashMap<LocalVar, usize> = HashMap::new();
    let mut addresses: HashSet<LocalVar> = HashSet::new();
    let mut excluded: HashSet<LocalVar> = HashSet::new();
    let mut compares: HashSet<*const IrExpr> = HashSet::new();
    statement_compares(body, &mut compares);
    let mut opaque = false;
    walk_block(body, 0, &mut |node, _| match node {
        Node::Opaque => opaque = true,
        Node::Expr(IrExpr::Ternary { cond, .. }) => condition_compares(cond, &mut compares),
        Node::Expr(
            e @ IrExpr::BinOp {
                op: BinOp::LCmp, ..
            },
        ) if compares.contains(&(e as *const IrExpr)) => {
            if let Some(local) = compared_local(e) {
                *allowed.entry(local).or_default() += 1;
            }
        }
        Node::Stmt(IrStmt::AssignLocal { dst, value })
            if dst.bucket == TypeBucket::Long && step(*dst, value).is_some() =>
        {
            *allowed.entry(*dst).or_default() += 1;
        }
        Node::Expr(IrExpr::Local(local, _)) if local.bucket == TypeBucket::Long => {
            *reads.entry(*local).or_default() += 1;
        }
        Node::Expr(IrExpr::PostIncLocal { var, .. }) => {
            excluded.insert(*var);
        }
        Node::Expr(IrExpr::Invoke { method, args, .. })
            if is_address_call(&method.owner, &method.name, &method.descriptor) =>
        {
            if let Some(IrExpr::Local(local, _)) = args.first()
                && local.bucket == TypeBucket::Long
            {
                *allowed.entry(*local).or_default() += 1;
                addresses.insert(*local);
            }
        }
        _ => {}
    });
    if opaque {
        return HashSet::new();
    }
    addresses
        .into_iter()
        .filter(|l| !params.contains(l) && !excluded.contains(l) && reads.get(l) == allowed.get(l))
        .collect()
}
