//! Reaching-definition webs of reference locals: a reused JVM local slot holds unrelated values
//! in different parts of a large method (packet handlers), and each web is one of them.

use std::collections::{BTreeSet, HashMap};

use crate::temps::{stmt_exprs, term_visit, visit_exprs_pub};
use crate::{IrExpr, IrMethod, IrStmt, IrType, LocalVar, TypeBucket};

#[derive(Default)]
pub(super) struct MethodWebs {
    /// `IrExpr::Local` pointer -> web id (disjoint live-range partition of `Ref` locals).
    pub(super) expr_web: HashMap<usize, u32>,
    /// `IrStmt::AssignLocal` pointer -> web id.
    pub(super) def_web: HashMap<usize, u32>,
    /// Method parameter `LocalVar` -> web id at entry.
    pub(super) param_web: HashMap<LocalVar, u32>,
}

type Defs = HashMap<LocalVar, BTreeSet<u32>>;

fn merge(dst: &mut Defs, src: &Defs) -> bool {
    let mut changed = false;
    for (lv, defs) in src {
        let into = dst.entry(*lv).or_default();
        for d in defs {
            changed |= into.insert(*d);
        }
    }
    changed
}

fn find(parent: &mut [u32], mut d: u32) -> u32 {
    while parent[d as usize] != d {
        let up = parent[parent[d as usize] as usize];
        parent[d as usize] = up;
        d = up;
    }
    d
}

/// Partition `TypeBucket::Ref` local variable definitions and uses in `m` into disjoint
/// reaching-definition webs so reused JVM local slots in large methods (e.g. packet handlers)
/// never merge unrelated values: the definitions that reach one use form one web.
pub(super) fn compute_ref_local_webs(m: &IrMethod) -> MethodWebs {
    let mut parent: Vec<u32> = Vec::new();
    let fresh = |parent: &mut Vec<u32>| {
        let d = parent.len() as u32;
        parent.push(d);
        d
    };
    let is_ref_def = |s: &IrStmt| match s {
        IrStmt::AssignLocal { dst, .. } if dst.bucket == TypeBucket::Ref => Some(*dst),
        _ => None,
    };

    // Each reference parameter and each assignment of a reference local is one definition.
    let mut stmt_def: HashMap<usize, u32> = HashMap::new();
    for b in &m.blocks {
        for s in &b.stmts {
            if is_ref_def(s).is_some() {
                stmt_def.insert(s as *const IrStmt as usize, fresh(&mut parent));
            }
        }
    }
    let mut param_def: HashMap<LocalVar, u32> = HashMap::new();
    for p in &m.params {
        if matches!(p.ir_type, IrType::Ref(_) | IrType::Array(_)) {
            let lv = LocalVar {
                slot: p.slot,
                bucket: TypeBucket::Ref,
            };
            param_def.insert(lv, fresh(&mut parent));
        }
    }
    if m.blocks.is_empty() {
        let mut webs = MethodWebs::default();
        for (lv, d) in param_def {
            webs.param_web.insert(lv, d);
        }
        return webs;
    }

    // Reaching definitions at each block entry. A handler can run after any statement of a
    // block it covers, so it receives every state the block passes through.
    let index: HashMap<u32, usize> = m
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let mut entry: Vec<Option<Defs>> = vec![None; m.blocks.len()];
    entry[0] = Some(
        param_def
            .iter()
            .map(|(lv, d)| (*lv, BTreeSet::from([*d])))
            .collect(),
    );
    loop {
        let mut changed = false;
        for (bi, b) in m.blocks.iter().enumerate() {
            let Some(start) = entry[bi].clone() else {
                continue;
            };
            let mut cur = start.clone();
            let mut any = start;
            for s in &b.stmts {
                if let Some(dst) = is_ref_def(s) {
                    let d = stmt_def[&(s as *const IrStmt as usize)];
                    cur.insert(dst, BTreeSet::from([d]));
                    merge(&mut any, &cur);
                }
            }
            for succ in b.terminator.successors() {
                if let Some(&si) = index.get(&succ) {
                    match &mut entry[si] {
                        Some(e) => changed |= merge(e, &cur),
                        slot @ None => {
                            *slot = Some(cur.clone());
                            changed = true;
                        }
                    }
                }
            }
            for edge in &b.exception_edges {
                if let Some(&hi) = index.get(&edge.handler_block) {
                    match &mut entry[hi] {
                        Some(e) => changed |= merge(e, &any),
                        slot @ None => {
                            *slot = Some(any.clone());
                            changed = true;
                        }
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Each use joins the definitions that reach it into one web.
    let mut use_def: HashMap<usize, u32> = HashMap::new();
    for (bi, b) in m.blocks.iter().enumerate() {
        let mut cur = entry[bi].clone().unwrap_or_default();
        let mut uses: Vec<(usize, LocalVar)> = Vec::new();
        let take = |uses: &mut Vec<(usize, LocalVar)>,
                    cur: &Defs,
                    parent: &mut Vec<u32>,
                    use_def: &mut HashMap<usize, u32>| {
            for (ptr, lv) in uses.drain(..) {
                let defs: Vec<u32> = cur
                    .get(&lv)
                    .map(|d| d.iter().copied().collect())
                    .unwrap_or_default();
                let first = match defs.first() {
                    Some(&d) => d,
                    None => fresh(parent),
                };
                for &d in &defs[defs.len().min(1)..] {
                    let (a, b) = (find(parent, first), find(parent, d));
                    if a != b {
                        parent[b as usize] = a;
                    }
                }
                use_def.insert(ptr, first);
            }
        };
        let note = |uses: &mut Vec<(usize, LocalVar)>, e: &IrExpr| {
            visit_exprs_pub(e, &mut |x| {
                if let IrExpr::Local(lv, _) = x
                    && lv.bucket == TypeBucket::Ref
                {
                    uses.push((x as *const IrExpr as usize, *lv));
                }
            });
        };
        for s in &b.stmts {
            // A statement reads before it assigns.
            for e in stmt_exprs(s) {
                note(&mut uses, e);
            }
            take(&mut uses, &cur, &mut parent, &mut use_def);
            if let Some(dst) = is_ref_def(s) {
                let d = stmt_def[&(s as *const IrStmt as usize)];
                cur.insert(dst, BTreeSet::from([d]));
            }
        }
        term_visit(&b.terminator, &mut |e| note(&mut uses, e));
        take(&mut uses, &cur, &mut parent, &mut use_def);
    }

    let mut webs = MethodWebs::default();
    for (ptr, d) in use_def {
        webs.expr_web.insert(ptr, find(&mut parent, d));
    }
    for (ptr, d) in stmt_def {
        webs.def_web.insert(ptr, find(&mut parent, d));
    }
    for (lv, d) in param_def {
        webs.param_web.insert(lv, find(&mut parent, d));
    }
    webs
}
