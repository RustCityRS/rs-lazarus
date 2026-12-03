//! Backward liveness of individual JVM local, stack-register and temporary assignments.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::temps::{can_discard, stmt_exprs, term_visit, visit_exprs_pub};
use crate::types::{ClassHierarchy, IrBlock, IrExpr, IrStmt, IrTerminator, LocalVar, StackReg};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Binding {
    Local(LocalVar),
    Stack(StackReg),
    Temp(u32),
}

fn read(expr: &IrExpr, reads: &mut Vec<Binding>) {
    match expr {
        IrExpr::Local(var, _) | IrExpr::PostIncLocal { var, .. } => {
            reads.push(Binding::Local(*var))
        }
        IrExpr::StackReg(reg, _) => reads.push(Binding::Stack(*reg)),
        IrExpr::Temp(id, _) => reads.push(Binding::Temp(*id)),
        _ => {}
    }
}

struct Statement {
    destination: Option<Binding>,
    reads: Vec<Binding>,
    discardable: bool,
    keep_store: bool,
}

impl Statement {
    fn new(stmt: &IrStmt, discardable: &impl Fn(&IrExpr) -> bool) -> Self {
        let (destination, pure) = match stmt {
            IrStmt::AssignLocal { dst, value } => (Some(Binding::Local(*dst)), discardable(value)),
            IrStmt::AssignStackReg { reg, value, .. } => {
                (Some(Binding::Stack(*reg)), discardable(value))
            }
            IrStmt::AssignTemp { id, value, .. } => (Some(Binding::Temp(*id)), discardable(value)),
            IrStmt::Expr(value) => (None, discardable(value)),
            _ => (None, false),
        };
        let mut reads = Vec::new();
        for e in stmt_exprs(stmt) {
            visit_exprs_pub(e, &mut |e| read(e, &mut reads));
        }
        Self {
            destination,
            reads,
            discardable: pure,
            keep_store: true,
        }
    }

    fn rewrite(self, stmt: IrStmt) -> Option<IrStmt> {
        if self.keep_store {
            return Some(stmt);
        }
        if self.discardable {
            return None;
        }
        match stmt {
            IrStmt::AssignLocal { value, .. }
            | IrStmt::AssignStackReg { value, .. }
            | IrStmt::AssignTemp { value, .. } => Some(IrStmt::Expr(value)),
            _ => unreachable!("only assignments have a destination"),
        }
    }
}

struct Block {
    statements: Vec<Statement>,
    successors: Vec<usize>,
    handlers: Vec<usize>,
    terminator_reads: Vec<Binding>,
    terminator_may_throw: bool,
}

impl Block {
    fn live_on_entry(&mut self, entries: &[HashSet<Binding>]) -> HashSet<Binding> {
        let mut live: HashSet<_> = self.terminator_reads.iter().copied().collect();
        for &succ in &self.successors {
            live.extend(&entries[succ]);
        }
        // An exception clears the JVM operand stack. Normal edges to the same block
        // still carry their stack values.
        let mut handler_live = HashSet::new();
        for &handler in &self.handlers {
            handler_live.extend(
                entries[handler]
                    .iter()
                    .copied()
                    .filter(|v| !matches!(v, Binding::Stack(_))),
            );
        }
        if self.terminator_may_throw {
            live.extend(&handler_live);
        }
        for stmt in self.statements.iter_mut().rev() {
            stmt.keep_store = stmt.destination.is_none_or(|dst| live.remove(&dst));
            if stmt.keep_store || !stmt.discardable {
                live.extend(&stmt.reads);
            }
            // A throwing RHS reaches the handler before its destination is overwritten.
            // Treat every observable evaluation as a possible exceptional exit.
            if !stmt.discardable {
                live.extend(&handler_live);
            }
        }
        live
    }
}

pub(super) fn prune(ir_blocks: &mut [IrBlock], owner: &str, hierarchy: &ClassHierarchy) {
    let index: HashMap<_, _> = ir_blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let discardable = |e: &IrExpr| can_discard(e, hierarchy, |class| class != owner);
    let mut predecessors = vec![Vec::new(); ir_blocks.len()];
    let mut blocks = Vec::with_capacity(ir_blocks.len());
    for (i, b) in ir_blocks.iter().enumerate() {
        let successors: Vec<_> = b
            .terminator
            .successors()
            .iter()
            .map(|id| index[id])
            .collect();
        let handlers: Vec<_> = b
            .exception_edges
            .iter()
            .map(|edge| index[&edge.handler_block])
            .collect();
        for &next in successors.iter().chain(&handlers) {
            predecessors[next].push(i);
        }
        let mut terminator_reads = Vec::new();
        term_visit(&b.terminator, &mut |e| read(e, &mut terminator_reads));
        let terminator_may_throw = !handlers.is_empty()
            && match &b.terminator {
                IrTerminator::CondBranch { .. } | IrTerminator::Throw(_) => true,
                IrTerminator::Return(Some(e)) | IrTerminator::Switch { expr: e, .. } => {
                    !discardable(e)
                }
                _ => false,
            };
        blocks.push(Block {
            statements: b
                .stmts
                .iter()
                .map(|s| Statement::new(s, &discardable))
                .collect(),
            successors,
            handlers,
            terminator_reads,
            terminator_may_throw,
        });
    }

    let mut entries = vec![HashSet::new(); blocks.len()];
    let mut work: VecDeque<_> = (0..blocks.len()).rev().collect();
    let mut queued = vec![true; blocks.len()];
    while let Some(i) = work.pop_front() {
        queued[i] = false;
        let live = blocks[i].live_on_entry(&entries);
        if entries[i] != live {
            entries[i] = live;
            for &pred in &predecessors[i] {
                if !queued[pred] {
                    work.push_back(pred);
                    queued[pred] = true;
                }
            }
        }
    }
    for (b, facts) in ir_blocks.iter_mut().zip(blocks) {
        if facts.statements.iter().any(|s| !s.keep_store) {
            b.stmts = facts
                .statements
                .into_iter()
                .zip(std::mem::take(&mut b.stmts))
                .filter_map(|(facts, stmt)| facts.rewrite(stmt))
                .collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{BinOp, BlockExceptionEdge, CmpOp, IrCondition, IrType, TypeBucket};
    use lazarus_classfile::MemberRef;

    fn local(slot: u16) -> LocalVar {
        LocalVar {
            slot,
            bucket: TypeBucket::Int,
        }
    }

    fn load(slot: u16) -> IrExpr {
        IrExpr::Local(local(slot), IrType::Int)
    }

    fn store(slot: u16, value: IrExpr) -> IrStmt {
        IrStmt::AssignLocal {
            dst: local(slot),
            value,
        }
    }

    fn binary(op: BinOp, lhs: IrExpr, rhs: IrExpr) -> IrExpr {
        IrExpr::BinOp {
            op,
            ty: IrType::Int,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
        }
    }

    fn block(id: u32, stmts: Vec<IrStmt>, terminator: IrTerminator) -> IrBlock {
        IrBlock {
            id,
            start_pc: id,
            stmts,
            terminator,
            exception_edges: vec![],
            is_handler_entry: false,
            handler_catch_type: None,
        }
    }

    #[test]
    fn drops_the_final_offset_update_and_keeps_the_loop_carried_value() {
        let init = store(0, IrExpr::IntConst(0));
        let update = store(0, binary(BinOp::IAdd, load(0), IrExpr::IntConst(1)));
        let snapshot = store(1, load(0));
        let mut blocks = [
            block(
                0,
                vec![init.clone(), store(2, IrExpr::IntConst(0))],
                IrTerminator::Goto(1),
            ),
            block(
                1,
                vec![],
                IrTerminator::CondBranch {
                    cond: IrCondition::IntCmp {
                        op: CmpOp::Lt,
                        lhs: load(0),
                        rhs: IrExpr::IntConst(3),
                    },
                    true_target: 2,
                    false_target: 3,
                },
            ),
            block(
                2,
                vec![
                    update.clone(),
                    store(2, binary(BinOp::IAdd, load(2), IrExpr::IntConst(5))),
                ],
                IrTerminator::Goto(1),
            ),
            block(
                3,
                vec![snapshot.clone(), update.clone()],
                IrTerminator::Return(Some(load(1))),
            ),
        ];
        prune(&mut blocks, "M", &ClassHierarchy::default());
        assert_eq!(blocks[0].stmts, [init]);
        assert_eq!(blocks[2].stmts, [update]);
        assert_eq!(blocks[3].stmts, [snapshot]);
    }

    #[test]
    fn overwritten_stores_preserve_conditional_rhs_writes_and_their_order() {
        let field = MemberRef {
            owner: "M".into(),
            name: "cursor".into(),
            descriptor: "I".into(),
            is_interface: false,
        };
        let rhs = IrExpr::Ternary {
            cond: Box::new(IrCondition::IntCmp {
                op: CmpOp::Eq,
                lhs: load(1),
                rhs: IrExpr::IntConst(0),
            }),
            then_expr: Box::new(IrExpr::PostIncField {
                receiver: Box::new(IrExpr::This("M".into())),
                field,
                delta: 1,
            }),
            else_expr: Box::new(IrExpr::PostIncLocal {
                var: local(2),
                delta: -1,
            }),
            ty: IrType::Int,
        };
        let divide = binary(BinOp::IDiv, IrExpr::IntConst(1), load(1));
        let last = store(0, IrExpr::IntConst(42));
        let mut blocks = [block(
            0,
            vec![
                store(0, rhs.clone()),
                store(0, divide.clone()),
                last.clone(),
            ],
            IrTerminator::Return(Some(load(0))),
        )];
        prune(&mut blocks, "M", &ClassHierarchy::default());
        assert_eq!(
            blocks[0].stmts,
            [IrStmt::Expr(rhs), IrStmt::Expr(divide), last]
        );
    }

    #[test]
    fn a_throwing_rhs_leaves_the_previous_value_for_the_catch() {
        let before = store(0, IrExpr::IntConst(7));
        let divide = binary(BinOp::IDiv, IrExpr::IntConst(8), load(1));
        let after = store(0, IrExpr::IntConst(9));
        let mut blocks = [
            block(0, vec![before.clone()], IrTerminator::Goto(1)),
            block(
                1,
                vec![store(0, divide.clone()), after.clone()],
                IrTerminator::Return(Some(load(0))),
            ),
            block(2, vec![], IrTerminator::Return(Some(load(0)))),
        ];
        blocks[1].exception_edges.push(BlockExceptionEdge {
            catch_type: None,
            handler_block: 2,
        });
        blocks[2].is_handler_entry = true;
        prune(&mut blocks, "M", &ClassHierarchy::default());
        assert_eq!(blocks[0].stmts, [before]);
        assert_eq!(blocks[1].stmts, [IrStmt::Expr(divide), after]);
    }
}
