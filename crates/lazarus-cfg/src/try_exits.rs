use std::collections::{BTreeMap, BTreeSet, HashSet};

use lazarus_ir::{BlockExceptionEdge, CmpOp, IrCondition, IrExpr, IrStmt, IrType};

use super::{LoopFrame, StructCtx, StructuredStmt, is_edge_suffix};

pub(super) struct TryExitScope {
    label: u32,
    temp: u32,
    targets: BTreeMap<u32, i32>,
    pub(super) loop_depth: usize,
}

impl StructCtx<'_> {
    pub(super) fn is_try_exit(&self, target: u32) -> bool {
        self.try_exits
            .borrow()
            .iter()
            .rev()
            .any(|scope| scope.targets.contains_key(&target))
    }

    pub(super) fn try_exit_jump(&self, target: u32) -> Option<Vec<StructuredStmt>> {
        self.try_exits.borrow().iter().rev().find_map(|scope| {
            let &index = scope.targets.get(&target)?;
            Some(vec![
                StructuredStmt::Ir(IrStmt::AssignTemp {
                    id: scope.temp,
                    ty: IrType::Int,
                    value: IrExpr::IntConst(index),
                }),
                StructuredStmt::BreakLabel(scope.label),
            ])
        })
    }

    /// A break exits the protected region even from inside a loop or switch. Run the selected
    /// continuation afterwards, under its own exception handlers (e.g. javac's inlined cleanup).
    pub(super) fn structure_try_exits(
        &self,
        mut exits: BTreeSet<u32>,
        join: Option<u32>,
        loops: &[LoopFrame],
        outer: &[BlockExceptionEdge],
        depth: usize,
        try_catch: impl FnOnce() -> Option<StructuredStmt>,
    ) -> Option<(Vec<StructuredStmt>, Option<u32>)> {
        // A handler can reach the enclosing join directly, bypassing all normal try exits.
        exits.extend(join);
        let targets = exits.into_iter().zip(0..).collect();
        let temp = self.alloc_temp()?;
        let label = self.alloc_label();
        self.try_exits.borrow_mut().push(TryExitScope {
            label,
            temp,
            targets,
            loop_depth: loops.len(),
        });
        let body = try_catch();
        let scope = self.try_exits.borrow_mut().pop()?;
        let mut out = vec![StructuredStmt::Labeled {
            label,
            body: Box::new(body?),
        }];
        let mut branches = Vec::new();
        for (target, index) in scope.targets {
            let body = if Some(target) == join {
                Vec::new()
            } else if let Some(jump) = self.region_jump(target, loops, true) {
                jump
            } else {
                if !is_edge_suffix(outer, self.ex_edges(target)) {
                    super::struct_debug_fail(7300);
                    return None;
                }
                self.structure_region(target, join, loops, outer, &mut HashSet::new(), depth + 1)?
            };
            branches.push((index, body));
        }
        out.extend(select_exit(temp, branches));
        Some((out, join))
    }

    /// Structures a loop with multiple distinct non-terminal exits by recording the chosen exit
    /// in a selector temp, breaking out of the labeled loop, and running the matching continuation
    /// up to `join`.
    pub(super) fn structure_loop_exits(
        &self,
        header: u32,
        exits: BTreeSet<u32>,
        join: Option<u32>,
        loops: &[LoopFrame],
        outer: &[BlockExceptionEdge],
        depth: usize,
    ) -> Option<(Vec<StructuredStmt>, Option<u32>)> {
        let targets: BTreeMap<u32, i32> = exits.into_iter().zip(0..).collect();
        let temp = self.alloc_temp()?;
        let label = self.alloc_label();
        let mut child_loops = loops.to_vec();
        child_loops.push(LoopFrame {
            label,
            header,
            exit: None,
            latch: None,
        });
        self.try_exits.borrow_mut().push(TryExitScope {
            label,
            temp,
            targets,
            loop_depth: loops.len(),
        });
        let body = self.structure_region(
            header,
            None,
            &child_loops,
            outer,
            &mut HashSet::new(),
            depth + 1,
        );
        let scope = self.try_exits.borrow_mut().pop()?;
        let mut out = vec![StructuredStmt::Labeled {
            label,
            body: Box::new(StructuredStmt::Loop { body: body? }),
        }];
        let mut branches = Vec::new();
        for (target, index) in scope.targets {
            let branch = if Some(target) == join {
                Vec::new()
            } else if let Some(jump) = self.region_jump(target, loops, true) {
                jump
            } else {
                if !is_edge_suffix(outer, self.ex_edges(target)) {
                    super::struct_debug_fail(7400);
                    return None;
                }
                self.structure_region(target, join, loops, outer, &mut HashSet::new(), depth + 1)?
            };
            branches.push((index, branch));
        }
        out.extend(select_exit(temp, branches));
        Some((out, join))
    }
}

/// The final arm is unconditional. Use conditionals so a continuation can still break an
/// enclosing loop, and split large exit tables in half to bound AST depth.
fn select_exit(temp: u32, mut exits: Vec<(i32, Vec<StructuredStmt>)>) -> Vec<StructuredStmt> {
    if exits.len() == 1 {
        return exits.pop().unwrap().1;
    }
    let right = exits.split_off(exits.len() / 2);
    let (op, bound) = if exits.len() == 1 {
        (CmpOp::Eq, exits[0].0)
    } else {
        (CmpOp::Lt, right[0].0)
    };
    vec![StructuredStmt::If {
        cond: IrCondition::IntCmp {
            op,
            lhs: IrExpr::Temp(temp, IrType::Int),
            rhs: IrExpr::IntConst(bound),
        },
        then_body: select_exit(temp, exits),
        else_body: select_exit(temp, right),
    }]
}
