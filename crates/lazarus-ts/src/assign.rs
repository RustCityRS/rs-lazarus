//! Local and temporary assignments in structured TypeScript. An unread store can lose its
//! binding. Only variables that may be read before assignment need a default initializer.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use lazarus_cfg::StructuredStmt;
use lazarus_ir::{ClassHierarchy, IrCondition, IrExpr, IrStmt, LocalVar};

use crate::fields::children;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Var {
    Local(LocalVar),
    Temp(u32),
}

/// Branch folding and loop reconstruction can remove the last read of a flag or a temporary.
pub fn prune_unread(
    body: &mut Vec<StructuredStmt>,
    hierarchy: &ClassHierarchy,
    owner: &str,
    lazy_classes: &BTreeSet<String>,
) {
    if crate::hoist::has_dispatch(body) {
        return;
    }
    loop {
        let (mut locals, mut local_writes) = (BTreeMap::new(), BTreeMap::new());
        let (mut temps, mut temp_writes) = (BTreeMap::new(), BTreeMap::new());
        crate::count_refs_stmts(
            body,
            &mut locals,
            &mut local_writes,
            &mut temps,
            &mut temp_writes,
        );
        local_writes.retain(|lv, writes| locals.get(lv) == Some(writes));
        temp_writes.retain(|id, writes| temps.get(id) == Some(writes));
        if local_writes.is_empty() && temp_writes.is_empty() {
            return;
        }
        let mut keep = |stmt: &mut IrStmt| {
            let value = match stmt {
                IrStmt::AssignLocal { dst, value } if local_writes.contains_key(dst) => value,
                IrStmt::AssignTemp { id, value, .. } if temp_writes.contains_key(id) => value,
                _ => return true,
            };
            if lazarus_ir::temps::can_discard(value, hierarchy, |cls| {
                cls != owner && lazy_classes.contains(cls)
            }) {
                return false;
            }
            *stmt = IrStmt::Expr(std::mem::replace(value, IrExpr::Null));
            true
        };
        body.retain_mut(|stmt| retain_ir_stores(stmt, &mut keep));
    }
}

fn retain_ir_stores(stmt: &mut StructuredStmt, keep: &mut impl FnMut(&mut IrStmt) -> bool) -> bool {
    match stmt {
        StructuredStmt::Ir(ir) => return keep(ir),
        StructuredStmt::Labeled { body, .. } => return retain_ir_stores(body, keep),
        StructuredStmt::For { init, step, .. } => {
            init.take_if(|ir| !keep(ir));
            step.take_if(|ir| !keep(ir));
        }
        _ => {}
    }
    crate::hoist::for_each_child_body(stmt, &mut |body| {
        body.retain_mut(|s| retain_ir_stores(s, keep));
    });
    true
}

/// The variables of `body` read where they may not have been assigned yet.
pub fn read_unassigned(body: &[StructuredStmt]) -> HashSet<Var> {
    let mut da = Da {
        early: HashSet::new(),
    };
    da.block(body, Some(HashSet::new()));
    da.early
}

/// The variables surely assigned at a point, or `None` where no path reaches it.
type State = Option<HashSet<Var>>;

/// Two paths meeting: what both assigned.
fn join(a: State, b: State) -> State {
    match (a, b) {
        (None, s) | (s, None) => s,
        (Some(a), Some(b)) => Some(a.intersection(&b).copied().collect()),
    }
}

struct Da {
    early: HashSet<Var>,
}

impl Da {
    fn block(&mut self, stmts: &[StructuredStmt], mut st: State) -> State {
        for s in stmts {
            st = self.stmt(s, st);
        }
        st
    }

    fn stmt(&mut self, s: &StructuredStmt, st: State) -> State {
        // code no path reaches is still read (cautiously, as if nothing were assigned)
        let cur = st.unwrap_or_default();
        match s {
            StructuredStmt::Ir(ir) => Some(self.ir(ir, cur)),
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.cond(cond, &cur);
                let a = self.block(then_body, Some(cur.clone()));
                let b = self.block(else_body, Some(cur));
                join(a, b)
            }
            // a loop is entered with what was assigned before it, and left (as far as this
            // reckons) with no more than that
            StructuredStmt::While { cond, body } => {
                self.cond(cond, &cur);
                self.block(body, Some(cur.clone()));
                Some(cur)
            }
            StructuredStmt::For {
                init,
                cond,
                step,
                body,
            } => {
                let cur = match init {
                    Some(i) => self.ir(i, cur),
                    None => cur,
                };
                self.cond(cond, &cur);
                self.block(body, Some(cur.clone()));
                if let Some(step) = step {
                    self.ir(step, cur.clone());
                }
                Some(cur)
            }
            StructuredStmt::DoWhile { body, cond } => {
                self.block(body, Some(cur.clone()));
                self.cond(cond, &cur);
                Some(cur)
            }
            StructuredStmt::Loop { body } | StructuredStmt::Block(body) => {
                self.block(body, Some(cur.clone()));
                Some(cur)
            }
            StructuredStmt::Switch {
                expr,
                cases,
                default,
            } => {
                self.expr(expr, &cur);
                for (_, b) in cases {
                    self.block(b, Some(cur.clone()));
                }
                self.block(default, Some(cur.clone()));
                Some(cur)
            }
            // a catch may start anywhere in its `try`
            StructuredStmt::TryCatch { try_body, catches } => {
                let mut out = self.block(try_body, Some(cur.clone()));
                for c in catches {
                    let end = self.block(&c.body, Some(cur.clone()));
                    out = join(out, end);
                }
                out
            }
            StructuredStmt::Labeled { body, .. } => {
                self.stmt(body, Some(cur.clone()));
                Some(cur)
            }
            StructuredStmt::Break
            | StructuredStmt::BreakLabel(_)
            | StructuredStmt::Continue
            | StructuredStmt::ContinueLabel(_) => None,
            StructuredStmt::Return(e) => {
                if let Some(e) = e {
                    self.expr(e, &cur);
                }
                None
            }
            StructuredStmt::ReturnBool(c) => {
                self.cond(c, &cur);
                None
            }
            StructuredStmt::Throw(e) => {
                self.expr(e, &cur);
                None
            }
            StructuredStmt::Dispatch { cases, .. } => {
                // jumps anywhere: nothing counts as assigned
                for c in cases {
                    for s in &c.stmts {
                        self.ir(s, HashSet::new());
                    }
                }
                Some(cur)
            }
        }
    }

    fn ir(&mut self, s: &IrStmt, mut cur: HashSet<Var>) -> HashSet<Var> {
        match s {
            IrStmt::AssignLocal { dst, value } => {
                self.expr(value, &cur);
                cur.insert(Var::Local(*dst));
            }
            IrStmt::AssignTemp { id, value, .. } => {
                self.expr(value, &cur);
                cur.insert(Var::Temp(*id));
            }
            IrStmt::AssignStackReg { value, .. }
            | IrStmt::PutStatic { value, .. }
            | IrStmt::Expr(value)
            | IrStmt::MonitorEnter(value)
            | IrStmt::MonitorExit(value) => self.expr(value, &cur),
            IrStmt::ArrayStore {
                array,
                index,
                value,
                ..
            } => {
                self.expr(array, &cur);
                self.expr(index, &cur);
                self.expr(value, &cur);
            }
            IrStmt::PutField {
                receiver, value, ..
            } => {
                self.expr(receiver, &cur);
                self.expr(value, &cur);
            }
        }
        cur
    }

    fn cond(&mut self, c: &IrCondition, cur: &HashSet<Var>) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                self.expr(lhs, cur);
                self.expr(rhs, cur);
            }
            IrCondition::IsNull { expr, .. } => self.expr(expr, cur),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                self.cond(a, cur);
                self.cond(b, cur);
            }
        }
    }

    fn expr(&mut self, e: &IrExpr, cur: &HashSet<Var>) {
        let read = match e {
            IrExpr::Local(lv, _) | IrExpr::PostIncLocal { var: lv, .. } => Some(Var::Local(*lv)),
            IrExpr::Temp(id, _) => Some(Var::Temp(*id)),
            _ => None,
        };
        if let Some(v) = read
            && !cur.contains(&v)
        {
            self.early.insert(v);
        }
        for c in children(e) {
            self.expr(c, cur);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_ir::{IrType, TypeBucket};

    #[test]
    fn pruning_a_folded_flag_preserves_the_value_read_by_a_postincrement() {
        let live = LocalVar {
            slot: 1,
            bucket: TypeBucket::Int,
        };
        let dead = LocalVar { slot: 2, ..live };
        let init = StructuredStmt::Ir(IrStmt::AssignLocal {
            dst: live,
            value: IrExpr::IntConst(7),
        });
        let ret = StructuredStmt::Return(Some(IrExpr::PostIncLocal {
            var: live,
            delta: 1,
        }));
        let mut body = vec![
            init.clone(),
            StructuredStmt::Ir(IrStmt::AssignTemp {
                id: 0,
                ty: IrType::Int,
                value: IrExpr::IntConst(1),
            }),
            StructuredStmt::Labeled {
                label: 1,
                body: Box::new(StructuredStmt::Ir(IrStmt::AssignLocal {
                    dst: dead,
                    value: IrExpr::Temp(0, IrType::Int),
                })),
            },
            ret.clone(),
        ];
        prune_unread(&mut body, &ClassHierarchy::default(), "M", &BTreeSet::new());
        assert_eq!(body, [init, ret]);
    }
}
