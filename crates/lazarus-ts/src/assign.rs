//! Definite assignment, as TypeScript reckons it (or more cautiously): the variables some read
//! of which may come before any assignment. Only those need the default value a declaration at
//! the top of the method gives them; the rest are declared bare (`let x: number;`).

use std::collections::HashSet;

use lazarus_cfg::StructuredStmt;
use lazarus_ir::{IrCondition, IrExpr, IrStmt, LocalVar};

use crate::fields::children;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Var {
    Local(LocalVar),
    Temp(u32),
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
            StructuredStmt::Loop { body } => {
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
