//! A specialized Queue must preserve its element type through its array snapshot as well.

use super::{FACTORY, Generics, NEXT, assignment, concrete, key, location};
use crate::fields::{stmt_exprs, term_exprs};
use lazarus_classfile::ClassFile;
use lazarus_ir::{InvokeKind, IrExpr, IrMethod, IrStmt, IrTerminator, temps::visit_exprs_pub};
use std::collections::HashSet;

pub(super) const TO_ARRAY: &str = "()[Ljava/lang/Object;";
const ABSTRACT_QUEUE: &str = "java/util/AbstractQueue";

fn super_snapshot(e: &IrExpr) -> bool {
    matches!(e, IrExpr::Invoke { kind: InvokeKind::Special, method, receiver: Some(r), args, .. }
        if matches!(r.as_ref(), IrExpr::This(_)) && method.owner == ABSTRACT_QUEUE
            && method.name == "toArray" && method.descriptor == TO_ARRAY && args.is_empty())
}

/// AbstractQueue returns a fresh copy. Local assignments and Arrays.sort preserve its
/// elements; an array store, an escape to a field or an opaque call can introduce anything.
pub(super) fn preserves_elements(m: &IrMethod) -> bool {
    if !concrete::sources(m).is_some_and(|sources| sources.into_iter().all(super_snapshot)) {
        return false;
    }
    let k = key(m);
    let assignments: Vec<_> = m
        .blocks
        .iter()
        .flat_map(|b| &b.stmts)
        .filter_map(|s| assignment(m, &k, s))
        .collect();
    let mut aliases = HashSet::new();
    loop {
        let count = aliases.len();
        for (dest, src) in &assignments {
            if super_snapshot(src) || location(&k, src).is_some_and(|l| aliases.contains(&l)) {
                aliases.insert(dest.clone());
            }
        }
        if count == aliases.len() {
            break;
        }
    }
    let snapshot =
        |e: &IrExpr| super_snapshot(e) || location(&k, e).is_some_and(|l| aliases.contains(&l));
    let independent = |e: &IrExpr| {
        let mut found = false;
        visit_exprs_pub(e, &mut |v| found |= snapshot(v));
        !found
    };
    m.blocks.iter().all(|b| {
        b.stmts.iter().all(|s| {
            if assignment(m, &k, s).is_some_and(|(_, value)| snapshot(value)) {
                return true;
            }
            if let IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Static,
                method,
                args,
                ..
            }) = s
                && method.owner == "java/util/Arrays"
                && method.name == "sort"
                && matches!(
                    method.descriptor.as_str(),
                    "([Ljava/lang/Object;)V" | "([Ljava/lang/Object;Ljava/util/Comparator;)V"
                )
                && let Some((array, rest)) = args.split_first()
                && snapshot(array)
                && rest.iter().all(&independent)
            {
                return true;
            }
            stmt_exprs(s).into_iter().all(&independent)
        }) && (matches!(&b.terminator, IrTerminator::Return(Some(e)) if snapshot(e))
            || term_exprs(&b.terminator).into_iter().all(&independent))
    })
}

pub(super) fn infer(g: &mut Generics, classes: &[ClassFile], methods: &[Vec<IrMethod>]) {
    for (cf, ms) in classes.iter().zip(methods) {
        if cf.super_class.as_deref() != Some(ABSTRACT_QUEUE)
            && !cf.interfaces.iter().any(|i| i == "java/util/Queue")
        {
            continue;
        }
        let c = &cf.this_class;
        if g.parametric_returns
            .contains(&(c.clone(), "iterator".into(), FACTORY.into()))
            && g.is_elem_param(
                &(c.clone(), "offer".into(), "(Ljava/lang/Object;)Z".into()),
                0,
            )
            && ["poll", "peek"]
                .iter()
                .all(|name| g.is_elem_return(&(c.clone(), (*name).into(), NEXT.into())))
            && cf
                .methods
                .iter()
                .filter(|m| !m.access_flags.is_static() && m.name == "toArray")
                .all(|m| {
                    m.descriptor == TO_ARRAY
                        && ms.iter().any(|ir| {
                            ir.method_name == m.name
                                && ir.descriptor == m.descriptor
                                && preserves_elements(ir)
                        })
                })
        {
            g.queue_contracts.insert(c.clone());
        }
    }
}
