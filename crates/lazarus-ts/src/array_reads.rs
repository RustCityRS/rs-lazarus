//! Share repeated array reads at the first point the JVM would evaluate them.

use std::collections::BTreeSet;

use lazarus_cfg::StructuredStmt;
use lazarus_ir::temps::{visit_exprs_mut, visit_exprs_pub};
use lazarus_ir::{BinOp, ClassHierarchy, IrCondition, IrExpr, IrStmt, IrType, LocalVar, StackReg};

use crate::fields::children;
use crate::hoist::{for_each_child_body, max_temp};

/// The write at the end of a straight-line assignment. A saved read expires if the write
/// changes its array or index, including anything used to compute them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Write {
    Local(LocalVar),
    Temp(u32),
    Stack(StackReg),
}

impl Write {
    fn value(self, ty: IrType) -> IrExpr {
        match self {
            Self::Local(dst) => IrExpr::Local(dst, ty),
            Self::Temp(id) => IrExpr::Temp(id, ty),
            Self::Stack(reg) => IrExpr::StackReg(reg, ty),
        }
    }

    fn affects(self, read: &IrExpr) -> bool {
        let mut hit = false;
        visit_exprs_pub(read, &mut |e| {
            hit |= match (self, e) {
                (Self::Local(a), IrExpr::Local(b, _)) => a == *b,
                (Self::Temp(a), IrExpr::Temp(b, _)) => a == *b,
                (Self::Stack(a), IrExpr::StackReg(b, _)) => a == *b,
                _ => false,
            };
        });
        hit
    }
}

struct Stage<'a> {
    operands: Vec<&'a mut IrExpr>,
    write: Option<Write>,
    before: Vec<StructuredStmt>,
}

impl<'a> Stage<'a> {
    fn new(operands: Vec<&'a mut IrExpr>, write: Option<Write>) -> Self {
        Self {
            operands,
            write,
            before: Vec::new(),
        }
    }

    fn condition(c: &'a mut IrCondition) -> Self {
        let operands = match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                vec![lhs, rhs]
            }
            IrCondition::IsNull { expr, .. } => vec![expr],
            // The right operand of a nested short-circuit expression may never run.
            IrCondition::And(..) | IrCondition::Or(..) => Vec::new(),
        };
        Self::new(operands, None)
    }
}

struct Reads<'a> {
    next_temp: u32,
    this_class: &'a str,
    lazy: &'a BTreeSet<String>,
    hierarchy: &'a ClassHierarchy,
}

pub(super) fn share_array_reads(
    body: &mut Vec<StructuredStmt>,
    this_class: &str,
    lazy: &BTreeSet<String>,
    hierarchy: &ClassHierarchy,
) {
    let mut reads = Reads {
        next_temp: max_temp(body).map_or(0, |n| n + 1),
        this_class,
        lazy,
        hierarchy,
    };
    reads.block(body);
}

impl Reads<'_> {
    /// A second evaluation has the same value after a successful first one. Calls, writes,
    /// volatile fields and class initialization can change even unrelated arrays through aliases.
    fn stable(&self, e: &IrExpr) -> bool {
        let stable_node = match e {
            IrExpr::Local(..)
            | IrExpr::Temp(..)
            | IrExpr::StackReg(..)
            | IrExpr::This(_)
            | IrExpr::Null
            | IrExpr::IntConst(_)
            | IrExpr::LongConst(_)
            | IrExpr::StringConst(_)
            | IrExpr::ArrayLoad { .. }
            | IrExpr::ArrayLength(_)
            | IrExpr::BinOp { .. }
            | IrExpr::UnOp { .. } => true,
            // Structural IR equality equates both signed zeroes. Arithmetic in an index can
            // distinguish them (for example, division by zero before conversion to an int).
            IrExpr::FloatConst(n) => n.to_bits() != (-0.0_f32).to_bits(),
            IrExpr::DoubleConst(n) => n.to_bits() != (-0.0_f64).to_bits(),
            IrExpr::GetStatic { field, .. } => {
                (field.owner == self.this_class || !self.lazy.contains(&field.owner))
                    && self.hierarchy.is_nonvolatile_field(field)
            }
            IrExpr::GetField { field, .. } => self.hierarchy.is_nonvolatile_field(field),
            _ => false,
        };
        stable_node && children(e).into_iter().all(|child| self.stable(child))
    }

    fn stable_stage(&self, s: &Stage<'_>) -> bool {
        !s.operands.is_empty() && s.operands.iter().all(|e| self.stable(e))
    }

    fn stages(&mut self, stages: &mut [Stage<'_>]) {
        // Work only across uninterrupted evaluations. An opaque stage separates the two sides.
        let mut next_temp = self.next_temp;
        for run in stages.split_mut(|s| !self.stable_stage(s)) {
            for i in 0..run.len() {
                share_first(&mut run[i..], &mut next_temp);
            }
        }
        self.next_temp = next_temp;
    }

    /// Each group starts with bindings that may run only after all preceding guards passed.
    fn condition_groups(
        &mut self,
        mut cond: IrCondition,
        allow_guards: bool,
    ) -> Vec<(Vec<StructuredStmt>, IrCondition)> {
        let and = !matches!(cond, IrCondition::Or(..));
        let mut terms = Vec::new();
        condition_terms(&mut cond, and, &mut terms);
        let mut stages: Vec<_> = terms
            .iter_mut()
            .map(|term| Stage::condition(term))
            .collect();
        if allow_guards {
            self.stages(&mut stages);
        } else {
            // An if/else must keep both branches. Only the first term always runs.
            let count = stages.iter().take_while(|s| self.stable_stage(s)).count();
            share_first(&mut stages[..count], &mut self.next_temp);
        }
        if stages.iter().skip(1).all(|s| s.before.is_empty()) {
            let before = std::mem::take(&mut stages[0].before);
            return vec![(before, cond)];
        }
        let prefixes: Vec<_> = stages.into_iter().map(|s| s.before).collect();
        let mut groups = Vec::new();
        for (term, before) in terms.into_iter().zip(prefixes) {
            if before.is_empty()
                && let Some((earlier, left)) = groups.pop()
            {
                let (left, right) = (Box::new(left), Box::new(term.clone()));
                groups.push((
                    earlier,
                    if and {
                        IrCondition::And(left, right)
                    } else {
                        IrCondition::Or(left, right)
                    },
                ));
            } else {
                groups.push((before, term.clone()));
            }
        }
        groups
    }

    fn block(&mut self, body: &mut Vec<StructuredStmt>) {
        if body.is_empty() {
            return;
        }
        for s in body.iter_mut() {
            for_each_child_body(s, &mut |b| self.block(b));
        }
        let mut out = Vec::with_capacity(body.len());
        let mut assignments = Vec::new();
        for mut s in std::mem::take(body) {
            match s {
                StructuredStmt::Ir(
                    IrStmt::AssignLocal { .. }
                    | IrStmt::AssignTemp { .. }
                    | IrStmt::AssignStackReg { .. },
                ) => {
                    assignments.push(s);
                    continue;
                }
                StructuredStmt::Return(Some(_)) | StructuredStmt::Throw(_) => {
                    assignments.push(s);
                    self.straight_line(&mut assignments, &mut out);
                    continue;
                }
                _ => self.straight_line(&mut assignments, &mut out),
            }
            match s {
                StructuredStmt::ReturnBool(cond) => {
                    let and = !matches!(cond, IrCondition::Or(..));
                    let mut groups = self.condition_groups(cond, true).into_iter().peekable();
                    while let Some((before, guard)) = groups.next() {
                        out.extend(before);
                        if groups.peek().is_some() {
                            out.push(StructuredStmt::If {
                                cond: if and { guard.invert() } else { guard },
                                then_body: vec![StructuredStmt::Return(Some(IrExpr::IntConst(
                                    i32::from(!and),
                                )))],
                                else_body: Vec::new(),
                            });
                        } else {
                            out.push(StructuredStmt::ReturnBool(guard));
                        }
                    }
                }
                StructuredStmt::If {
                    cond,
                    mut then_body,
                    mut else_body,
                } => {
                    let can_nest = matches!(cond, IrCondition::And(..)) && else_body.is_empty();
                    for (mut before, cond) in
                        self.condition_groups(cond, can_nest).into_iter().rev()
                    {
                        before.push(StructuredStmt::If {
                            cond,
                            then_body,
                            else_body: std::mem::take(&mut else_body),
                        });
                        then_body = before;
                    }
                    out.extend(then_body);
                }
                _ => {
                    let mut stage = match &mut s {
                        StructuredStmt::Switch { expr, .. } => Some(Stage::new(vec![expr], None)),
                        StructuredStmt::Ir(
                            store @ (IrStmt::ArrayStore { .. } | IrStmt::PutField { .. }),
                        ) => Some(Stage::new(lazarus_ir::temps::stmt_exprs_mut(store), None)),
                        _ => None,
                    };
                    if let Some(stage) = &mut stage {
                        self.stages(std::slice::from_mut(stage));
                        out.append(&mut stage.before);
                    }
                    out.push(s);
                }
            }
        }
        self.straight_line(&mut assignments, &mut out);
        *body = out;
    }

    fn straight_line(
        &mut self,
        statements: &mut Vec<StructuredStmt>,
        out: &mut Vec<StructuredStmt>,
    ) {
        if statements.is_empty() {
            return;
        }
        let mut stages: Vec<_> = statements
            .iter_mut()
            .map(|s| {
                let (e, write) = match s {
                    StructuredStmt::Ir(IrStmt::AssignLocal { dst, value }) => {
                        (value, Some(Write::Local(*dst)))
                    }
                    StructuredStmt::Ir(IrStmt::AssignTemp { id, value, .. }) => {
                        (value, Some(Write::Temp(*id)))
                    }
                    StructuredStmt::Ir(IrStmt::AssignStackReg { reg, value, .. }) => {
                        (value, Some(Write::Stack(*reg)))
                    }
                    StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => (e, None),
                    _ => unreachable!(),
                };
                Stage::new(vec![e], write)
            })
            .collect();
        self.stages(&mut stages);
        let prefixes: Vec<_> = stages.into_iter().map(|s| s.before).collect();
        for (prefix, s) in prefixes.into_iter().zip(statements.drain(..)) {
            out.extend(prefix);
            out.push(s);
        }
    }
}

fn condition_terms<'a>(c: &'a mut IrCondition, and: bool, out: &mut Vec<&'a mut IrCondition>) {
    match (and, c) {
        (true, IrCondition::And(a, b)) | (false, IrCondition::Or(a, b)) => {
            condition_terms(a, and, out);
            condition_terms(b, and, out);
        }
        (_, term) => out.push(term),
    }
}

/// Reads that can be moved in front of this evaluation. Stop at its first possible exception,
/// unless that operation is part of the read itself. Try the whole access before its subarrays.
fn leading<'a>(e: &'a IrExpr, reads: &mut Vec<&'a IrExpr>) -> bool {
    if matches!(e, IrExpr::ArrayLoad { .. }) {
        reads.push(e);
    }
    if !children(e).into_iter().all(|child| leading(child, reads)) {
        return false;
    }
    match e {
        IrExpr::ArrayLoad { .. }
        | IrExpr::ArrayLength(_)
        | IrExpr::BinOp {
            op: BinOp::IDiv | BinOp::IRem | BinOp::LDiv | BinOp::LRem,
            ..
        } => false,
        IrExpr::GetField { receiver, .. } => matches!(receiver.as_ref(), IrExpr::This(_)),
        _ => true,
    }
}

fn next_read(stages: &[Stage<'_>]) -> Option<(IrExpr, usize)> {
    let mut candidates = Vec::new();
    for e in &stages.first()?.operands {
        if !leading(e, &mut candidates) {
            break;
        }
    }
    for read in candidates {
        let span = stages
            .iter()
            .position(|s| s.write.is_some_and(|w| w.affects(read)))
            .map_or(stages.len(), |i| i + 1);
        let mut uses = 0;
        for s in &stages[..span] {
            for e in &s.operands {
                visit_exprs_pub(e, &mut |x| {
                    if x == read {
                        uses += 1;
                    }
                });
                if uses > 1 {
                    return Some((read.clone(), span));
                }
            }
        }
    }
    None
}

fn share_first(stages: &mut [Stage<'_>], next_temp: &mut u32) {
    while let Some((read, span)) = next_read(stages) {
        let ty = read.ty();
        // A JVM assignment can already hold the value. Its destination must still contain it
        // when the last use is evaluated (a write in that last statement happens afterwards).
        let existing = stages[0].write.filter(|dst| {
            matches!(stages[0].operands.as_slice(), [e] if **e == read)
                && stages[..span - 1]
                    .iter()
                    .skip(1)
                    .all(|s| s.write != Some(*dst))
        });
        let (value, start) = if let Some(dst) = existing {
            (dst.value(ty), 1)
        } else {
            let id = *next_temp;
            *next_temp += 1;
            stages[0]
                .before
                .push(StructuredStmt::Ir(IrStmt::AssignTemp {
                    id,
                    ty: ty.clone(),
                    value: read.clone(),
                }));
            (IrExpr::Temp(id, ty), 0)
        };
        for stage in &mut stages[start..span] {
            for operand in &mut stage.operands {
                visit_exprs_mut(operand, &mut |e| {
                    if *e == read {
                        *e = value.clone();
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::MemberRef;
    use lazarus_ir::{ArrayElemType, CmpOp, InvokeKind, TypeBucket};

    fn optimize(mut body: Vec<StructuredStmt>) -> Vec<StructuredStmt> {
        share_array_reads(
            &mut body,
            "Example",
            &BTreeSet::new(),
            &ClassHierarchy::default(),
        );
        body
    }

    fn local(slot: u16, ty: IrType) -> IrExpr {
        IrExpr::Local(
            LocalVar {
                slot,
                bucket: ty.bucket(),
            },
            ty,
        )
    }

    fn array(slot: u16, elem: ArrayElemType) -> IrExpr {
        local(slot, IrType::Array(Box::new(elem)))
    }

    fn load(array: IrExpr, index: IrExpr) -> IrExpr {
        let IrType::Array(elem) = array.ty() else {
            panic!("expected array")
        };
        IrExpr::ArrayLoad {
            elem: *elem,
            array: Box::new(array),
            index: Box::new(index),
        }
    }

    fn calc(op: BinOp, lhs: IrExpr, rhs: IrExpr) -> IrExpr {
        IrExpr::BinOp {
            op,
            lhs: Box::new(lhs),
            rhs: Box::new(rhs),
            ty: IrType::Int,
        }
    }

    fn cmp(op: CmpOp, lhs: IrExpr, rhs: IrExpr) -> IrCondition {
        IrCondition::IntCmp { op, lhs, rhs }
    }

    fn and(a: IrCondition, b: IrCondition) -> IrCondition {
        IrCondition::And(Box::new(a), Box::new(b))
    }

    fn or(a: IrCondition, b: IrCondition) -> IrCondition {
        IrCondition::Or(Box::new(a), Box::new(b))
    }

    fn less_than_length(i: IrExpr, arr: IrExpr) -> IrCondition {
        cmp(CmpOp::Lt, i, IrExpr::ArrayLength(Box::new(arr)))
    }

    fn bind(id: u32, value: IrExpr) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::AssignTemp {
            id,
            ty: value.ty(),
            value,
        })
    }

    fn branch(cond: IrCondition, then_body: Vec<StructuredStmt>) -> StructuredStmt {
        StructuredStmt::If {
            cond,
            then_body,
            else_body: Vec::new(),
        }
    }

    fn guard(cond: IrCondition, result: bool) -> StructuredStmt {
        branch(
            cond,
            vec![StructuredStmt::Return(Some(IrExpr::IntConst(i32::from(
                result,
            ))))],
        )
    }

    #[test]
    fn reads_each_dimension_after_its_guard() {
        let x = local(1, IrType::Int);
        let z = local(2, IrType::Int);
        let grid = array(
            0,
            ArrayElemType::Array(Box::new(ArrayElemType::Array(Box::new(
                ArrayElemType::Byte,
            )))),
        );
        let plane = load(grid, IrExpr::IntConst(1));
        let row = load(plane.clone(), x.clone());
        let nonnegative = and(
            cmp(CmpOp::Ge, x.clone(), IrExpr::IntConst(0)),
            cmp(CmpOp::Ge, z.clone(), IrExpr::IntConst(0)),
        );
        let tile = |row| cmp(CmpOp::Ne, load(row, z.clone()), IrExpr::IntConst(0));
        let cond = and(
            nonnegative.clone(),
            and(
                less_than_length(x.clone(), plane.clone()),
                and(less_than_length(z.clone(), row.clone()), tile(row.clone())),
            ),
        );
        let p = IrExpr::Temp(0, plane.ty());
        let r = IrExpr::Temp(1, row.ty());
        assert_eq!(
            optimize(vec![StructuredStmt::ReturnBool(cond)]),
            vec![
                guard(nonnegative.invert(), false),
                bind(0, plane),
                guard(less_than_length(x.clone(), p.clone()).invert(), false),
                bind(1, load(p, x)),
                StructuredStmt::ReturnBool(and(less_than_length(z.clone(), r.clone()), tile(r))),
            ]
        );
    }

    #[test]
    fn short_circuit_or_returns_true_before_a_potentially_throwing_read() {
        let i = local(0, IrType::Int);
        let read = load(array(1, ArrayElemType::Int), i.clone());
        let first = cmp(CmpOp::Lt, i, IrExpr::IntConst(0));
        let either = |value: IrExpr| {
            or(
                cmp(CmpOp::Eq, value.clone(), IrExpr::IntConst(5)),
                cmp(CmpOp::Lt, value, IrExpr::IntConst(0)),
            )
        };
        let cond = or(first.clone(), either(read.clone()));
        assert_eq!(
            optimize(vec![StructuredStmt::ReturnBool(cond)]),
            vec![
                guard(first, true),
                bind(0, read),
                StructuredStmt::ReturnBool(either(IrExpr::Temp(0, IrType::Int))),
            ]
        );
    }

    #[test]
    fn a_guarded_if_keeps_the_lookup_inside_the_branch() {
        let i = local(0, IrType::Int);
        let read = load(array(1, ArrayElemType::Int), i.clone());
        let first = cmp(CmpOp::Ge, i, IrExpr::IntConst(0));
        let both = |v: IrExpr| {
            and(
                cmp(CmpOp::Ge, v.clone(), IrExpr::IntConst(3)),
                cmp(CmpOp::Le, v, IrExpr::IntConst(9)),
            )
        };
        let body = vec![StructuredStmt::Return(None)];
        let cond = and(first.clone(), both(read.clone()));
        assert_eq!(
            optimize(vec![branch(cond.clone(), body.clone())]),
            vec![branch(
                first,
                vec![
                    bind(0, read),
                    branch(both(IrExpr::Temp(0, IrType::Int)), body.clone())
                ]
            ),]
        );
        let with_else = StructuredStmt::If {
            cond,
            then_body: body,
            else_body: vec![StructuredStmt::Throw(IrExpr::Null)],
        };
        assert_eq!(optimize(vec![with_else.clone()]), vec![with_else]);
    }

    #[test]
    fn shares_the_whole_read_and_reuses_an_existing_assignment() {
        let a = array(0, ArrayElemType::Array(Box::new(ArrayElemType::Int)));
        let read = load(load(a, IrExpr::IntConst(0)), IrExpr::IntConst(1));
        let tmp = IrExpr::Temp(0, IrType::Int);
        let sum = StructuredStmt::Return(Some(calc(BinOp::IAdd, read.clone(), read.clone())));
        assert_eq!(
            optimize(vec![sum]),
            vec![
                bind(0, read.clone()),
                StructuredStmt::Return(Some(calc(BinOp::IAdd, tmp.clone(), tmp.clone()))),
            ]
        );
        let assignment = bind(0, read.clone());
        let other_write = bind(1, IrExpr::IntConst(12));
        assert_eq!(
            optimize(vec![
                assignment.clone(),
                other_write.clone(),
                StructuredStmt::Return(Some(read.clone()))
            ]),
            vec![
                assignment.clone(),
                other_write,
                StructuredStmt::Return(Some(tmp)),
            ]
        );
        let overwritten = bind(0, IrExpr::IntConst(12));
        let saved = IrExpr::Temp(1, IrType::Int);
        assert_eq!(
            optimize(vec![
                assignment,
                overwritten.clone(),
                StructuredStmt::Return(Some(read.clone()))
            ]),
            vec![
                bind(1, read),
                bind(0, saved.clone()),
                overwritten,
                StructuredStmt::Return(Some(saved)),
            ]
        );
    }

    #[test]
    fn index_changes_alias_stores_and_calls_end_reuse() {
        let a = array(0, ArrayElemType::Int);
        let i = LocalVar {
            slot: 1,
            bucket: TypeBucket::Int,
        };
        let read = load(a.clone(), IrExpr::Local(i, IrType::Int));
        let call = IrExpr::Invoke {
            kind: InvokeKind::Static,
            method: MemberRef {
                owner: "Example".into(),
                name: "change".into(),
                descriptor: "()I".into(),
                is_interface: false,
            },
            receiver: None,
            args: Vec::new(),
            ret_ty: IrType::Int,
        };
        let writes = [
            StructuredStmt::Ir(IrStmt::AssignLocal {
                dst: i,
                value: IrExpr::IntConst(2),
            }),
            StructuredStmt::Ir(IrStmt::AssignLocal {
                dst: LocalVar {
                    slot: 0,
                    bucket: TypeBucket::Ref,
                },
                value: IrExpr::Null,
            }),
            StructuredStmt::Ir(IrStmt::ArrayStore {
                elem: ArrayElemType::Int,
                array: array(2, ArrayElemType::Int),
                index: IrExpr::IntConst(0),
                value: IrExpr::IntConst(9),
            }),
            bind(1, IrExpr::PostIncLocal { var: i, delta: 1 }),
            bind(1, call.clone()),
            StructuredStmt::Ir(IrStmt::Expr(call.clone())),
        ];
        for stmt in writes {
            let body = vec![
                bind(0, read.clone()),
                stmt,
                StructuredStmt::Return(Some(read.clone())),
            ];
            assert_eq!(optimize(body.clone()), body);
        }
        let call_between = calc(BinOp::IAdd, calc(BinOp::IAdd, read.clone(), call), read);
        let body = vec![StructuredStmt::Return(Some(call_between))];
        assert_eq!(optimize(body.clone()), body);
    }

    #[test]
    fn keeps_exception_order_and_preserves_predicates_without_shared_reads() {
        let i = local(0, IrType::Int);
        let read = load(array(1, ArrayElemType::Int), i.clone());
        let read_twice = calc(BinOp::IAdd, read.clone(), read);
        for earlier in [
            IrExpr::ArrayLength(Box::new(array(2, ArrayElemType::Byte))),
            load(array(2, ArrayElemType::Byte), i.clone()),
            calc(BinOp::IDiv, IrExpr::IntConst(1), i.clone()),
        ] {
            let body = vec![StructuredStmt::Return(Some(calc(
                BinOp::IAdd,
                earlier,
                read_twice.clone(),
            )))];
            assert_eq!(optimize(body.clone()), body);
        }
        let term = cmp(CmpOp::Eq, i, IrExpr::IntConst(2));
        let body = vec![StructuredStmt::ReturnBool(and(
            term.clone(),
            and(term.clone(), term),
        ))];
        assert_eq!(optimize(body.clone()), body);
    }
}
