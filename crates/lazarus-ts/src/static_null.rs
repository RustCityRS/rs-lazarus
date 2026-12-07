//! TypeScript remembers that a static field was set to null even across Java calls that
//! can replace it. Widen a clear only when it reaches a use that needs the declared type.

use std::collections::HashSet;

use lazarus_cfg::StructuredStmt;
use lazarus_classfile::MemberRef;
use lazarus_ir::{ArrayElemType, IrCondition, IrExpr, IrMethod, IrStmt};

use crate::bounds::SafeAccesses;
use crate::fields::{FieldKey, children, stmt_exprs, term_exprs};
use crate::{raw_array_load, raw_array_store};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Cleared<'a> {
    Static(&'a MemberRef),
    ThisField(&'a MemberRef),
}

pub(super) fn widened_writes(
    method: &IrMethod,
    body: &[StructuredStmt],
    safe_accesses: &SafeAccesses,
    fixed_ctor_params: &dyn Fn(&str) -> bool,
    nullable_field_key: &dyn Fn(&MemberRef) -> Option<FieldKey>,
    is_array_fill: &dyn Fn(&StructuredStmt) -> bool,
) -> HashSet<*const IrStmt> {
    let mut cleared_static = HashSet::new();
    let mut cleared_this = HashSet::new();
    for s in method.blocks.iter().flat_map(|b| &b.stmts) {
        match s {
            IrStmt::PutStatic {
                field,
                value: IrExpr::Null,
            } => {
                cleared_static.insert(field);
            }
            IrStmt::PutField {
                receiver: IrExpr::This(_),
                field,
                value: IrExpr::Null,
            } => {
                cleared_this.insert(field);
            }
            _ => {}
        }
    }
    let mut writes = HashSet::new();
    if cleared_static.is_empty() && cleared_this.is_empty() {
        return writes;
    }
    // Shutdown methods can clear hundreds of fields without observing any of them.
    let mut observed = HashSet::new();
    let mut read_members = HashSet::new();
    for block in &method.blocks {
        for expr in block
            .stmts
            .iter()
            .flat_map(stmt_exprs)
            .chain(term_exprs(&block.terminator))
        {
            lazarus_ir::temps::visit_exprs_pub(expr, &mut |e| {
                if let IrExpr::GetField { field, .. } | IrExpr::GetStatic { field, .. } = e
                    && field.descriptor.starts_with(['[', 'L'])
                    && let Some(key) = nullable_field_key(field)
                {
                    read_members.insert(key);
                }
                match e {
                    IrExpr::GetStatic { field, .. } => {
                        if let Some(&field) = cleared_static.get(field) {
                            observed.insert(Cleared::Static(field));
                        }
                    }
                    IrExpr::GetField {
                        receiver, field, ..
                    } if matches!(receiver.as_ref(), IrExpr::This(_)) => {
                        if let Some(&field) = cleared_this.get(field) {
                            observed.insert(Cleared::ThisField(field));
                        }
                    }
                    _ => {}
                }
            });
        }
    }
    for target in observed {
        let mut uses = Uses {
            target,
            safe_accesses,
            fixed_ctor_params,
            nullable_field_key,
            is_array_fill,
            read_members: &read_members,
            writes: &mut writes,
            labels: Vec::new(),
        };
        uses.block(body, false, Exits::default());
    }
    writes
}

/// Whether a use is reachable after taking each kind of nonlocal exit.
#[derive(Clone, Copy, Default)]
struct Exits {
    on_break: bool,
    on_continue: bool,
    on_throw: bool,
}

struct Uses<'a> {
    target: Cleared<'a>,
    safe_accesses: &'a SafeAccesses,
    fixed_ctor_params: &'a dyn Fn(&str) -> bool,
    nullable_field_key: &'a dyn Fn(&MemberRef) -> Option<FieldKey>,
    is_array_fill: &'a dyn Fn(&StructuredStmt) -> bool,
    read_members: &'a HashSet<FieldKey>,
    writes: &'a mut HashSet<*const IrStmt>,
    labels: Vec<(u32, Exits)>,
}

impl Uses<'_> {
    fn direct_read(&self, expr: &IrExpr) -> bool {
        match (self.target, expr) {
            (Cleared::Static(target), IrExpr::GetStatic { field, .. }) => field == target,
            (
                Cleared::ThisField(target),
                IrExpr::GetField {
                    receiver, field, ..
                },
            ) => matches!(receiver.as_ref(), IrExpr::This(_)) && field == target,
            _ => false,
        }
    }

    fn reads(&self, expr: &IrExpr) -> bool {
        match expr {
            IrExpr::GetStatic { .. } => self.direct_read(expr),
            IrExpr::GetField { .. } if self.direct_read(expr) => true,
            // The checked primitive helpers accept null and return a fixed scalar type.
            // A raw index or a generic object load still depends on the array's type.
            IrExpr::ArrayLoad { elem, array, index }
                if self.direct_read(array)
                    && !matches!(elem, ArrayElemType::Ref(_) | ArrayElemType::Array(_))
                    && !(self.safe_accesses.load(expr) && raw_array_load(elem)) =>
            {
                self.reads(index)
            }
            IrExpr::NewObject { class, args, .. } if (self.fixed_ctor_params)(class) => {
                // A concrete Java constructor accepts a nullable reference or the emitter
                // asserts it at the call. Only computations inside its arguments need widening.
                args.iter()
                    .any(|arg| !self.direct_read(arg) && self.reads(arg))
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => self.condition(cond) || self.reads(then_expr) || self.reads(else_expr),
            _ => children(expr).into_iter().any(|e| self.reads(e)),
        }
    }

    fn condition(&self, cond: &IrCondition) -> bool {
        match cond {
            // Checking a literal null against null is well typed. Any dereference in the
            // branch is a separate read and will already have made the write live.
            IrCondition::IsNull { expr, .. } if self.direct_read(expr) => false,
            IrCondition::IsNull { expr, .. } => self.reads(expr),
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                self.reads(lhs) || self.reads(rhs)
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                self.condition(a) || self.condition(b)
            }
        }
    }

    fn ir(&mut self, s: &IrStmt, after: bool) -> bool {
        match (self.target, s) {
            (Cleared::Static(target), IrStmt::PutStatic { field, value }) if field == target => {
                if after && matches!(value, IrExpr::Null) {
                    self.writes.insert(s);
                }
                return self.reads(value);
            }
            (
                Cleared::ThisField(target),
                IrStmt::PutField {
                    receiver: IrExpr::This(_),
                    field,
                    value,
                },
            ) if field == target => {
                if after && matches!(value, IrExpr::Null) {
                    self.writes.insert(s);
                }
                return self.reads(value);
            }
            _ => {}
        }
        match s {
            // Copying null to a nullable destination type-checks. If the method also reads
            // that destination, TypeScript can propagate the narrowing to the copy.
            IrStmt::PutField { field, value, .. } | IrStmt::PutStatic { field, value }
                if self.direct_read(value)
                    && let Some(key) = (self.nullable_field_key)(field)
                    && !self.read_members.contains(&key) =>
            {
                return after
                    || matches!(s, IrStmt::PutField { receiver, .. } if self.reads(receiver));
            }
            IrStmt::ArrayStore {
                elem,
                array,
                index,
                value,
            } if self.direct_read(array)
                && !matches!(elem, ArrayElemType::Ref(_) | ArrayElemType::Array(_))
                && !(self.safe_accesses.store(s) && raw_array_store(elem)) =>
            {
                return after || self.reads(index) || self.reads(value);
            }
            _ => {}
        }
        after || stmt_exprs(s).iter().any(|e| self.reads(e))
    }

    fn block(&mut self, body: &[StructuredStmt], mut after: bool, exits: Exits) -> bool {
        for stmt in body.iter().rev() {
            after = self.stmt(stmt, after, exits, None);
        }
        after
    }

    fn stmt(
        &mut self,
        stmt: &StructuredStmt,
        after: bool,
        exits: Exits,
        label: Option<u32>,
    ) -> bool {
        use StructuredStmt::*;
        let before = match stmt {
            Ir(s) => self.ir(s, after),
            If {
                cond,
                then_body,
                else_body,
            } => {
                let a = self.block(then_body, after, exits);
                let b = self.block(else_body, after, exits);
                a || b || self.condition(cond)
            }
            Switch {
                expr,
                cases,
                default,
            } => {
                let arm_exits = Exits {
                    on_break: after,
                    ..exits
                };
                let mut live = self.block(default, after, arm_exits);
                for (_, arm) in cases {
                    live |= self.block(arm, after, arm_exits);
                }
                live || self.reads(expr)
            }
            // A fill replaces the element stores with direct calls to array.fill(...).
            For { body, .. }
                if body.iter().any(|s| matches!(s, Ir(IrStmt::ArrayStore { array, .. }) if self.direct_read(array)))
                    && (self.is_array_fill)(stmt) => true,
            While { cond, body } | DoWhile { cond, body } | For { cond, body, .. } => {
                let (init, step) = match stmt {
                    For { init, step, .. } => (init.as_deref(), step.as_deref()),
                    _ => (None, None),
                };
                let test = self.condition(cond) || after || exits.on_throw;
                let enters = self.loop_body(body, step, test, after, exits, label);
                let live = enters || (!matches!(stmt, DoWhile { .. }) && test);
                init.map_or(live, |s| self.ir(s, live))
            }
            Loop { body } => self.loop_body(body, None, false, after, exits, label),
            Block(body) => self.block(body, after, exits),
            Labeled { label, body } => {
                self.labels.push((
                    *label,
                    Exits {
                        on_break: after,
                        ..exits
                    },
                ));
                let live = self.stmt(body, after, exits, Some(*label));
                self.labels.pop();
                live
            }
            Break => exits.on_break,
            Continue => exits.on_continue,
            BreakLabel(id) | ContinueLabel(id) => self
                .labels
                .iter()
                .rev()
                .find(|(label, _)| label == id)
                .is_none_or(|(_, target)| {
                    if matches!(stmt, BreakLabel(_)) {
                        target.on_break
                    } else {
                        target.on_continue
                    }
                }),
            Return(e) => e.as_ref().is_some_and(|e| self.reads(e)),
            ReturnBool(cond) => self.condition(cond),
            Throw(e) => self.reads(e),
            TryCatch { try_body, catches } => {
                let mut on_throw = exits.on_throw;
                let mut normal = after;
                for catch in catches {
                    let finally = catch.catch_type.as_deref() == Some(lazarus_cfg::FINALLY_CATCH);
                    // A finally runs on ordinary completion and also before resuming a jump.
                    let resumes_jump = finally
                        && (exits.on_throw
                            || exits.on_break
                            || exits.on_continue
                            || self.labels.iter().any(|(_, e)| e.on_break || e.on_continue));
                    let live = self.block(&catch.body, after || resumes_jump, exits);
                    on_throw |= live;
                    if finally {
                        normal = live;
                    }
                }
                self.block(try_body, normal, Exits { on_throw, ..exits })
            }
            Dispatch { cases, .. } => {
                // The program counter can take any path through these irreducible blocks.
                let live = after
                    || exits.on_throw
                    || cases.iter().any(|c| {
                        c.stmts
                            .iter()
                            .flat_map(stmt_exprs)
                            .chain(term_exprs(&c.terminator))
                            .any(|e| self.reads(e))
                    });
                for case in cases {
                    for s in &case.stmts {
                        self.ir(s, live);
                    }
                }
                live
            }
        };
        before || exits.on_throw
    }

    fn loop_body(
        &mut self,
        body: &[StructuredStmt],
        step: Option<&IrStmt>,
        test: bool,
        after: bool,
        exits: Exits,
        label: Option<u32>,
    ) -> bool {
        // One back edge suffices for this boolean may-use analysis. If the first pass
        // discovers a read, repeat with that read reachable on the next iteration.
        for entered in [false, true] {
            let tail = test || entered;
            let on_continue = step.map_or(tail, |s| self.ir(s, tail)) || exits.on_throw;
            let targets = Exits {
                on_break: after,
                on_continue,
                ..exits
            };
            if let Some((id, saved)) = self.labels.last_mut()
                && Some(*id) == label
            {
                *saved = targets;
            }
            if !self.block(body, on_continue, targets) {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_cfg::StructuredCatch;
    use lazarus_ir::{ArrayElemType, IrType};

    fn field() -> MemberRef {
        MemberRef {
            owner: "Cache".into(),
            name: "layer".into(),
            descriptor: "[I".into(),
            is_interface: false,
        }
    }

    fn clear() -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::PutStatic {
            field: field(),
            value: IrExpr::Null,
        })
    }

    fn load() -> IrExpr {
        IrExpr::GetStatic {
            field: field(),
            ty: IrType::Array(Box::new(ArrayElemType::Int)),
        }
    }

    fn read() -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::Expr(IrExpr::ArrayLength(Box::new(load()))))
    }

    fn widened(body: &[StructuredStmt]) -> HashSet<*const IrStmt> {
        let mut writes = HashSet::new();
        Uses {
            target: Cleared::Static(&field()),
            safe_accesses: &SafeAccesses::default(),
            fixed_ctor_params: &|class| class == "DataFile",
            nullable_field_key: &|_| None,
            is_array_fill: &|_| false,
            read_members: &HashSet::new(),
            writes: &mut writes,
            labels: Vec::new(),
        }
        .block(body, false, Exits::default());
        writes
    }

    #[test]
    fn only_the_clear_reaching_a_dereference_is_widened() {
        let body = vec![read(), clear(), clear(), read(), clear()];
        let StructuredStmt::Ir(observed) = &body[2] else {
            unreachable!()
        };
        assert_eq!(widened(&body), HashSet::from([observed as *const _]));
    }

    #[test]
    fn passing_a_field_to_a_concrete_constructor_needs_no_cast() {
        let construct = |class: &str, descriptor: &str, arg| {
            StructuredStmt::Return(Some(IrExpr::NewObject {
                class: class.into(),
                ctor_desc: descriptor.into(),
                args: vec![arg],
            }))
        };
        assert!(widened(&[clear(), construct("DataFile", "([I)V", load())]).is_empty());
        let length = IrExpr::ArrayLength(Box::new(load()));
        assert_eq!(
            widened(&[clear(), construct("DataFile", "(I)V", length)]).len(),
            1
        );
        assert_eq!(
            widened(&[clear(), construct("Box", "(Ljava/lang/Object;)V", load())]).len(),
            1
        );
    }

    #[test]
    fn a_read_in_another_branch_or_a_null_check_needs_no_cast() {
        let test = IrCondition::IsNull {
            is_null: true,
            expr: load(),
        };
        let body = vec![
            StructuredStmt::If {
                cond: test.clone(),
                then_body: vec![clear()],
                else_body: vec![read()],
            },
            StructuredStmt::ReturnBool(test),
        ];
        assert!(widened(&body).is_empty());
    }

    #[test]
    fn continue_reaches_a_read_on_the_next_iteration() {
        let body = [StructuredStmt::Loop {
            body: vec![read(), clear(), StructuredStmt::Continue],
        }];
        assert_eq!(widened(&body).len(), 1);
        let body = [StructuredStmt::Loop {
            body: vec![read(), clear(), StructuredStmt::Break],
        }];
        assert!(widened(&body).is_empty());
    }

    #[test]
    fn exception_can_reach_a_handler_before_the_next_store() {
        let body = [StructuredStmt::TryCatch {
            try_body: vec![clear(), StructuredStmt::Throw(IrExpr::Null), clear()],
            catches: vec![StructuredCatch {
                catch_type: None,
                body: vec![read()],
            }],
        }];
        assert_eq!(widened(&body).len(), 1);
    }

    #[test]
    fn this_field_clear_reaching_a_dereference_is_widened() {
        let this_expr = IrExpr::This("Cache".into());
        let clear_this = StructuredStmt::Ir(IrStmt::PutField {
            receiver: this_expr.clone(),
            field: field(),
            value: IrExpr::Null,
        });
        let load_this = IrExpr::GetField {
            receiver: Box::new(this_expr),
            field: field(),
            ty: IrType::Array(Box::new(ArrayElemType::Int)),
        };
        let body = vec![
            clear_this,
            StructuredStmt::If {
                cond: IrCondition::IsNull {
                    is_null: true,
                    expr: load_this.clone(),
                },
                then_body: vec![StructuredStmt::Return(Some(IrExpr::IntConst(0)))],
                else_body: vec![],
            },
            StructuredStmt::Return(Some(IrExpr::ArrayLength(Box::new(load_this)))),
        ];
        let mut writes = HashSet::new();
        Uses {
            target: Cleared::ThisField(&field()),
            safe_accesses: &SafeAccesses::default(),
            fixed_ctor_params: &|_| false,
            nullable_field_key: &|_| None,
            is_array_fill: &|_| false,
            read_members: &HashSet::new(),
            writes: &mut writes,
            labels: Vec::new(),
        }
        .block(&body, false, Exits::default());
        let StructuredStmt::Ir(expected) = &body[0] else {
            unreachable!()
        };
        assert_eq!(writes, HashSet::from([expected as *const _]));
    }
}

#[cfg(test)]
#[path = "static_null/tests.rs"]
mod use_tests;
