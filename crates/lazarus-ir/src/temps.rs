//! Removing the temporaries the lifter introduces for duplicated stack values (`dup`, `dup2`,
//! `dup_x1`, ...) and for keeping evaluation order around side effects.
//!
//! Every rewrite here is justified by an explicit effect model: which locals, stack registers,
//! temps, fields, statics and array element types an expression reads or writes, whether it may
//! call out (and so read or write any heap location) and whether it may throw. A temp's value is
//! moved or copied to a use only when nothing evaluated in between can change what the value
//! reads, and, for a value with effects of its own, when nothing observable happens in between.
//! None of it depends on the client revision: it only looks at bytecode-level patterns.

use std::collections::{HashMap, HashSet};

use crate::types::{
    ArrayElemType, BinOp, IrBlock, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, IrType,
    LocalVar, StackReg,
};

/// A storage location an expression may read or write.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Loc {
    Local(LocalVar),
    Stack(StackReg),
    Temp(u32),
    /// A field by owner and name, on any receiver (receivers are not tracked).
    Field(String, String),
    Static(String, String),
    /// Elements of arrays of one element kind.
    Array(ElemKind),
}

/// Array element kinds that can alias one another: a store to an `int[]` can never change a
/// `byte[]` element, but any reference array may be any other (covariance).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ElemKind {
    Boolean,
    Byte,
    Short,
    Char,
    Int,
    Long,
    Float,
    Double,
    Ref,
}

impl ElemKind {
    fn of(elem: &ArrayElemType) -> Self {
        match elem {
            ArrayElemType::Boolean => ElemKind::Boolean,
            ArrayElemType::Byte => ElemKind::Byte,
            ArrayElemType::Short => ElemKind::Short,
            ArrayElemType::Char => ElemKind::Char,
            ArrayElemType::Int => ElemKind::Int,
            ArrayElemType::Long => ElemKind::Long,
            ArrayElemType::Float => ElemKind::Float,
            ArrayElemType::Double => ElemKind::Double,
            ArrayElemType::Ref(_) | ArrayElemType::Array(_) => ElemKind::Ref,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Effects {
    reads: Vec<Loc>,
    writes: Vec<Loc>,
    /// Calls out (methods, constructors, `toString` in string concatenation, monitors): may read
    /// and write any heap location, and is itself observable.
    calls: bool,
    /// May throw (null dereference, bounds, casts, division, allocation sizes, calls).
    throws: bool,
    /// Allocates an object whose identity matters (so the expression cannot be duplicated).
    allocates: bool,
}

impl Effects {
    fn merge(&mut self, other: Effects) {
        self.reads.extend(other.reads);
        self.writes.extend(other.writes);
        self.calls |= other.calls;
        self.throws |= other.throws;
        self.allocates |= other.allocates;
    }

    fn writes_heap(&self) -> bool {
        self.calls
            || self
                .writes
                .iter()
                .any(|l| matches!(l, Loc::Field(..) | Loc::Static(..) | Loc::Array(_)))
    }

    fn reads_heap(&self) -> bool {
        self.calls
            || self
                .reads
                .iter()
                .any(|l| matches!(l, Loc::Field(..) | Loc::Static(..) | Loc::Array(_)))
    }

    /// Whether these effects can change anything `value` reads.
    fn clobbers(&self, value: &Effects) -> bool {
        if self.calls && value.reads_heap() {
            return true;
        }
        self.writes
            .iter()
            .any(|w| value.reads.iter().any(|r| w == r))
    }

    /// Nothing anyone could observe: only writes to locals, stack registers and temps.
    fn silent(&self) -> bool {
        !self.calls && !self.throws && !self.writes_heap()
    }
}

fn expr_effects(e: &IrExpr, out: &mut Effects) {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_) => {}
        IrExpr::Local(lv, _) => out.reads.push(Loc::Local(*lv)),
        IrExpr::Temp(id, _) => out.reads.push(Loc::Temp(*id)),
        IrExpr::StackReg(r, _) => out.reads.push(Loc::Stack(*r)),
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            expr_effects(lhs, out);
            expr_effects(rhs, out);
            if matches!(op, BinOp::IDiv | BinOp::IRem | BinOp::LDiv | BinOp::LRem) {
                out.throws = true;
            }
        }
        IrExpr::UnOp { operand, .. } => expr_effects(operand, out),
        IrExpr::ArrayLoad { elem, array, index } => {
            expr_effects(array, out);
            expr_effects(index, out);
            out.reads.push(Loc::Array(ElemKind::of(elem)));
            out.throws = true;
        }
        IrExpr::ArrayLength(a) => {
            expr_effects(a, out);
            out.throws = true;
        }
        IrExpr::GetStatic { field, .. } => out
            .reads
            .push(Loc::Static(field.owner.clone(), field.name.clone())),
        IrExpr::GetField {
            field, receiver, ..
        } => {
            expr_effects(receiver, out);
            out.reads
                .push(Loc::Field(field.owner.clone(), field.name.clone()));
            if !matches!(receiver.as_ref(), IrExpr::This(_)) {
                out.throws = true;
            }
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                expr_effects(r, out);
            }
            for a in args {
                expr_effects(a, out);
            }
            out.calls = true;
            out.throws = true;
        }
        IrExpr::Alloc(_) => {
            out.calls = true;
            out.allocates = true;
        }
        IrExpr::NewExternal { args, .. } | IrExpr::NewObject { args, .. } => {
            for a in args {
                expr_effects(a, out);
            }
            out.calls = true;
            out.throws = true;
            out.allocates = true;
        }
        IrExpr::NewArray { length, .. } => {
            expr_effects(length, out);
            out.throws = true;
            out.allocates = true;
        }
        IrExpr::ArrayInit { elements, .. } => {
            for x in elements {
                expr_effects(x, out);
            }
            out.allocates = true;
        }
        IrExpr::MultiANewArray { dims, .. } => {
            for d in dims {
                expr_effects(d, out);
            }
            out.throws = true;
            out.allocates = true;
        }
        IrExpr::CheckCast { expr, .. } => {
            expr_effects(expr, out);
            out.throws = true;
        }
        IrExpr::InstanceOf { expr, .. } => expr_effects(expr, out),
        IrExpr::StringConcat(parts) => {
            for p in parts {
                expr_effects(p, out);
            }
            // Concatenating an object calls its toString().
            out.calls = true;
            out.throws = true;
            out.allocates = true;
        }
        IrExpr::PostIncField {
            receiver, field, ..
        } => {
            expr_effects(receiver, out);
            let loc = Loc::Field(field.owner.clone(), field.name.clone());
            out.reads.push(loc.clone());
            out.writes.push(loc);
            out.throws = true;
        }
        IrExpr::PostIncStatic { field, .. } => {
            let loc = Loc::Static(field.owner.clone(), field.name.clone());
            out.reads.push(loc.clone());
            out.writes.push(loc);
        }
        IrExpr::PostIncLocal { var, .. } => {
            out.reads.push(Loc::Local(*var));
            out.writes.push(Loc::Local(*var));
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_effects(cond, out);
            expr_effects(then_expr, out);
            expr_effects(else_expr, out);
        }
    }
}

fn cond_effects(c: &IrCondition, out: &mut Effects) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_effects(lhs, out);
            expr_effects(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => expr_effects(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_effects(a, out);
            cond_effects(b, out);
        }
    }
}

fn effects_of(e: &IrExpr) -> Effects {
    let mut out = Effects::default();
    expr_effects(e, &mut out);
    out
}

/// Whether evaluating a discarded value can be skipped at its original program point.
pub fn can_discard(
    e: &IrExpr,
    hierarchy: &crate::types::ClassHierarchy,
    may_initialize: impl Fn(&str) -> bool,
) -> bool {
    let effects = effects_of(e);
    if effects.calls || effects.throws || effects.allocates || !effects.writes.is_empty() {
        return false;
    }
    if !effects.reads_heap() {
        return true;
    }
    let mut plain_reads = true;
    visit_exprs(e, &mut |expr| match expr {
        IrExpr::GetStatic { field, .. } => {
            plain_reads &= !may_initialize(&field.owner) && hierarchy.is_nonvolatile_field(field);
        }
        IrExpr::GetField { field, .. } => plain_reads &= hierarchy.is_nonvolatile_field(field),
        _ => {}
    });
    plain_reads
}

/// The whole statement's effects, its final store included.
fn stmt_effects(s: &IrStmt) -> Effects {
    let mut out = Effects::default();
    match s {
        IrStmt::AssignLocal { dst, value } => {
            expr_effects(value, &mut out);
            out.writes.push(Loc::Local(*dst));
        }
        IrStmt::AssignTemp { id, value, .. } => {
            expr_effects(value, &mut out);
            out.writes.push(Loc::Temp(*id));
        }
        IrStmt::AssignStackReg { reg, value, .. } => {
            expr_effects(value, &mut out);
            out.writes.push(Loc::Stack(*reg));
        }
        IrStmt::ArrayStore {
            elem,
            array,
            index,
            value,
        } => {
            expr_effects(array, &mut out);
            expr_effects(index, &mut out);
            expr_effects(value, &mut out);
            out.writes.push(Loc::Array(ElemKind::of(elem)));
            out.throws = true;
        }
        IrStmt::PutStatic { field, value } => {
            expr_effects(value, &mut out);
            out.writes
                .push(Loc::Static(field.owner.clone(), field.name.clone()));
        }
        IrStmt::PutField {
            field,
            receiver,
            value,
        } => {
            expr_effects(receiver, &mut out);
            expr_effects(value, &mut out);
            out.writes
                .push(Loc::Field(field.owner.clone(), field.name.clone()));
            if !matches!(receiver, IrExpr::This(_)) {
                out.throws = true;
            }
        }
        IrStmt::Expr(value) => expr_effects(value, &mut out),
        IrStmt::MonitorEnter(v) | IrStmt::MonitorExit(v) => {
            expr_effects(v, &mut out);
            out.calls = true;
            out.throws = true;
        }
    }
    out
}

/// Walks the expressions of a statement in JVM evaluation order, calling `visit` with the effects
/// of everything evaluated before each occurrence of `Temp(id)`. Stops (returns false) if `visit`
/// returns false.
struct OccurrenceWalk<'a> {
    id: u32,
    before: Effects,
    /// Inside a ternary branch or the right side of `&&` / `||`: evaluated only sometimes.
    conditional: usize,
    visit: &'a mut dyn FnMut(&Effects, bool) -> bool,
    ok: bool,
}

impl OccurrenceWalk<'_> {
    fn expr(&mut self, e: &IrExpr) {
        if !self.ok {
            return;
        }
        match e {
            IrExpr::Temp(id, _) if *id == self.id => {
                if !(self.visit)(&self.before, self.conditional > 0) {
                    self.ok = false;
                }
                self.before.reads.push(Loc::Temp(*id));
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                self.expr(lhs);
                self.expr(rhs);
                self.add_own(e);
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. } => {
                self.expr(operand);
                self.add_own(e);
            }
            IrExpr::ArrayLoad { array, index, .. } => {
                self.expr(array);
                self.expr(index);
                self.add_own(e);
            }
            IrExpr::GetField { receiver, .. } | IrExpr::PostIncField { receiver, .. } => {
                self.expr(receiver);
                self.add_own(e);
            }
            IrExpr::Invoke { receiver, args, .. } => {
                if let Some(r) = receiver {
                    self.expr(r);
                }
                for a in args {
                    self.expr(a);
                }
                self.add_own(e);
            }
            IrExpr::NewExternal { args, .. }
            | IrExpr::NewObject { args, .. }
            | IrExpr::StringConcat(args)
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::MultiANewArray { dims: args, .. } => {
                for a in args {
                    self.expr(a);
                }
                self.add_own(e);
            }
            IrExpr::NewArray { length, .. } => {
                self.expr(length);
                self.add_own(e);
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                self.cond(cond);
                self.conditional += 1;
                self.expr(then_expr);
                self.expr(else_expr);
                self.conditional -= 1;
            }
            other => {
                let mut fx = Effects::default();
                expr_effects(other, &mut fx);
                self.before.merge(fx);
            }
        }
    }

    /// The node's own effect, after its operands (a call, a load, an increment).
    fn add_own(&mut self, e: &IrExpr) {
        match e {
            IrExpr::Invoke { .. }
            | IrExpr::NewExternal { .. }
            | IrExpr::NewObject { .. }
            | IrExpr::StringConcat(_) => {
                self.before.calls = true;
                self.before.throws = true;
            }
            IrExpr::ArrayLoad { elem, .. } => {
                self.before.reads.push(Loc::Array(ElemKind::of(elem)));
                self.before.throws = true;
            }
            IrExpr::GetField {
                field, receiver, ..
            } => {
                self.before
                    .reads
                    .push(Loc::Field(field.owner.clone(), field.name.clone()));
                if !matches!(receiver.as_ref(), IrExpr::This(_)) {
                    self.before.throws = true;
                }
            }
            IrExpr::PostIncField { field, .. } => {
                let loc = Loc::Field(field.owner.clone(), field.name.clone());
                self.before.reads.push(loc.clone());
                self.before.writes.push(loc);
                self.before.throws = true;
            }
            IrExpr::BinOp { op, .. } => {
                if matches!(op, BinOp::IDiv | BinOp::IRem | BinOp::LDiv | BinOp::LRem) {
                    self.before.throws = true;
                }
            }
            IrExpr::ArrayLength(_)
            | IrExpr::CheckCast { .. }
            | IrExpr::NewArray { .. }
            | IrExpr::MultiANewArray { .. } => self.before.throws = true,
            _ => {}
        }
    }

    fn cond(&mut self, c: &IrCondition) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                self.expr(lhs);
                self.expr(rhs);
            }
            IrCondition::IsNull { expr, .. } => self.expr(expr),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                self.cond(a);
                self.conditional += 1;
                self.cond(b);
                self.conditional -= 1;
            }
        }
    }

    fn stmt(&mut self, s: &IrStmt) {
        match s {
            IrStmt::AssignLocal { value, .. }
            | IrStmt::AssignTemp { value, .. }
            | IrStmt::AssignStackReg { value, .. }
            | IrStmt::PutStatic { value, .. }
            | IrStmt::Expr(value)
            | IrStmt::MonitorEnter(value)
            | IrStmt::MonitorExit(value) => self.expr(value),
            IrStmt::ArrayStore {
                array,
                index,
                value,
                ..
            } => {
                self.expr(array);
                self.expr(index);
                self.expr(value);
            }
            IrStmt::PutField {
                receiver, value, ..
            } => {
                self.expr(receiver);
                self.expr(value);
            }
        }
    }

    fn term(&mut self, t: &IrTerminator) {
        match t {
            IrTerminator::CondBranch { cond, .. } => self.cond(cond),
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => self.expr(expr),
            _ => {}
        }
    }
}

/// An expression that can be evaluated again at another point with the same result and no
/// extra effects, provided nothing it reads is written in between: small reads of variables,
/// fields, statics and array elements. Allocations and calls never qualify.
fn duplicable(e: &IrExpr, budget: &mut i32) -> bool {
    *budget -= 1;
    if *budget < 0 {
        return false;
    }
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_)
        | IrExpr::Local(..)
        | IrExpr::Temp(..)
        | IrExpr::StackReg(..)
        | IrExpr::GetStatic { .. } => true,
        IrExpr::GetField { receiver, .. } => duplicable(receiver, budget),
        IrExpr::ArrayLoad { array, index, .. } => {
            duplicable(array, budget) && duplicable(index, budget)
        }
        IrExpr::ArrayLength(a) => duplicable(a, budget),
        IrExpr::CheckCast { expr, .. } => duplicable(expr, budget),
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            !matches!(op, BinOp::IDiv | BinOp::IRem | BinOp::LDiv | BinOp::LRem)
                && duplicable(lhs, budget)
                && duplicable(rhs, budget)
        }
        IrExpr::UnOp { operand, .. } => duplicable(operand, budget),
        _ => false,
    }
}

fn count_in_expr(e: &IrExpr, id: u32) -> usize {
    let mut n = 0;
    visit_exprs(e, &mut |x| {
        if matches!(x, IrExpr::Temp(t, _) if *t == id) {
            n += 1;
        }
    });
    n
}

fn visit_exprs(e: &IrExpr, f: &mut dyn FnMut(&IrExpr)) {
    f(e);
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            visit_exprs(lhs, f);
            visit_exprs(rhs, f);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        } => visit_exprs(operand, f),
        IrExpr::ArrayLoad { array, index, .. } => {
            visit_exprs(array, f);
            visit_exprs(index, f);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                visit_exprs(r, f);
            }
            for a in args {
                visit_exprs(a, f);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::StringConcat(args)
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. } => {
            for a in args {
                visit_exprs(a, f);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            visit_cond_exprs(cond, f);
            visit_exprs(then_expr, f);
            visit_exprs(else_expr, f);
        }
        _ => {}
    }
}

pub(crate) fn visit_cond_exprs(c: &IrCondition, f: &mut dyn FnMut(&IrExpr)) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            visit_exprs(lhs, f);
            visit_exprs(rhs, f);
        }
        IrCondition::IsNull { expr, .. } => visit_exprs(expr, f),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            visit_cond_exprs(a, f);
            visit_cond_exprs(b, f);
        }
    }
}

pub fn stmt_exprs(s: &IrStmt) -> Vec<&IrExpr> {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => vec![value],
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => vec![array, index, value],
        IrStmt::PutField {
            receiver, value, ..
        } => vec![receiver, value],
    }
}

fn count_in_stmt(s: &IrStmt, id: u32) -> usize {
    stmt_exprs(s)
        .into_iter()
        .map(|e| count_in_expr(e, id))
        .sum()
}

fn count_in_cond(c: &IrCondition, id: u32) -> usize {
    let mut n = 0;
    visit_cond_exprs(c, &mut |x| {
        if matches!(x, IrExpr::Temp(t, _) if *t == id) {
            n += 1;
        }
    });
    n
}

fn count_in_term(t: &IrTerminator, id: u32) -> usize {
    match t {
        IrTerminator::CondBranch { cond, .. } => count_in_cond(cond, id),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => count_in_expr(expr, id),
        _ => 0,
    }
}

fn replace_in_expr(e: &mut IrExpr, id: u32, with: &IrExpr) {
    if matches!(e, IrExpr::Temp(t, _) if *t == id) {
        *e = with.clone();
        return;
    }
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            replace_in_expr(lhs, id, with);
            replace_in_expr(rhs, id, with);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        } => replace_in_expr(operand, id, with),
        IrExpr::ArrayLoad { array, index, .. } => {
            replace_in_expr(array, id, with);
            replace_in_expr(index, id, with);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                replace_in_expr(r, id, with);
            }
            for a in args {
                replace_in_expr(a, id, with);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::StringConcat(args)
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. } => {
            for a in args {
                replace_in_expr(a, id, with);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            replace_in_cond(cond, id, with);
            replace_in_expr(then_expr, id, with);
            replace_in_expr(else_expr, id, with);
        }
        _ => {}
    }
}

fn replace_in_cond(c: &mut IrCondition, id: u32, with: &IrExpr) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            replace_in_expr(lhs, id, with);
            replace_in_expr(rhs, id, with);
        }
        IrCondition::IsNull { expr, .. } => replace_in_expr(expr, id, with),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            replace_in_cond(a, id, with);
            replace_in_cond(b, id, with);
        }
    }
}

fn replace_in_stmt(s: &mut IrStmt, id: u32, with: &IrExpr) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => replace_in_expr(value, id, with),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            replace_in_expr(array, id, with);
            replace_in_expr(index, id, with);
            replace_in_expr(value, id, with);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            replace_in_expr(receiver, id, with);
            replace_in_expr(value, id, with);
        }
    }
}

fn replace_in_term(t: &mut IrTerminator, id: u32, with: &IrExpr) {
    match t {
        IrTerminator::CondBranch { cond, .. } => replace_in_cond(cond, id, with),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => replace_in_expr(expr, id, with),
        _ => {}
    }
}

/// Where each temp is assigned and used across the whole method, so only temps defined and used
/// in one block are touched.
fn temp_census(method: &IrMethod) -> (HashMap<u32, usize>, HashMap<u32, usize>, HashMap<u32, u32>) {
    let mut defs: HashMap<u32, usize> = HashMap::new();
    let mut uses: HashMap<u32, usize> = HashMap::new();
    let mut home: HashMap<u32, u32> = HashMap::new();
    for b in &method.blocks {
        let mut note = |e: &IrExpr| {
            visit_exprs(e, &mut |x| {
                if let IrExpr::Temp(t, _) = x {
                    *uses.entry(*t).or_default() += 1;
                }
            });
        };
        for s in &b.stmts {
            if let IrStmt::AssignTemp { id, .. } = s {
                *defs.entry(*id).or_default() += 1;
                home.insert(*id, b.id);
            }
            for e in stmt_exprs(s) {
                note(e);
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => visit_cond_exprs(cond, &mut |x| {
                if let IrExpr::Temp(t, _) = x {
                    *uses.entry(*t).or_default() += 1;
                }
            }),
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => note(expr),
            _ => {}
        }
    }
    (defs, uses, home)
}

/// For temp `id` defined at `b.stmts[def]` with value effects `val`, checks every use after it in
/// the block: `ok(between, first)` gets the effects evaluated between the definition and the
/// use (`first` for the first use). Returns the number of uses seen, or None if `ok` refused one.
fn check_uses(
    b: &IrBlock,
    def: usize,
    id: u32,
    ok: &mut dyn FnMut(&Effects, bool, bool) -> bool,
) -> Option<usize> {
    let mut between = Effects::default();
    let mut seen = 0usize;
    for s in &b.stmts[def + 1..] {
        if count_in_stmt(s, id) > 0 {
            let start = between.clone();
            let mut refused = false;
            let mut visit = |before: &Effects, conditional: bool| {
                let mut all = start.clone();
                all.merge(before.clone());
                let first = seen == 0;
                seen += 1;
                if ok(&all, first, conditional) {
                    true
                } else {
                    refused = true;
                    false
                }
            };
            let mut walk = OccurrenceWalk {
                id,
                before: Effects::default(),
                conditional: 0,
                visit: &mut visit,
                ok: true,
            };
            walk.stmt(s);
            if refused {
                return None;
            }
        }
        between.merge(stmt_effects(s));
    }
    if count_in_term(&b.terminator, id) > 0 {
        let start = between.clone();
        let mut refused = false;
        let mut visit = |before: &Effects, conditional: bool| {
            let mut all = start.clone();
            all.merge(before.clone());
            let first = seen == 0;
            seen += 1;
            if ok(&all, first, conditional) {
                true
            } else {
                refused = true;
                false
            }
        };
        let mut walk = OccurrenceWalk {
            id,
            before: Effects::default(),
            conditional: 0,
            visit: &mut visit,
            ok: true,
        };
        walk.term(&b.terminator);
        if refused {
            return None;
        }
    }
    Some(seen)
}

/// Whether value `val` (with effects `vfx`) may be evaluated after `between` instead of before
/// it: nothing in between changes what it reads, and its own effects stay in the same order
/// relative to everything observable.
fn movable_past(vfx: &Effects, between: &Effects, in_try: bool, conditional: bool) -> bool {
    if between.clobbers(vfx) {
        return false;
    }
    // A value that writes (an increment inside it) keeps its order with anything touching that.
    if vfx
        .writes
        .iter()
        .any(|w| between.reads.contains(w) || between.writes.contains(w))
    {
        return false;
    }
    let effectful = vfx.calls || vfx.writes_heap() || !vfx.writes.is_empty();
    if conditional && (effectful || vfx.throws || vfx.allocates) {
        // It would only happen on some paths.
        return false;
    }
    if effectful {
        // Its effects must not trade places with anything observable.
        return between.silent();
    }
    if vfx.throws {
        // A throw must not move past a heap effect or another throw (it would now happen after
        // them) nor, inside a try, past local writes the handler could see.
        if between.calls || between.writes_heap() || between.throws {
            return false;
        }
        if in_try && !between.writes.is_empty() {
            return false;
        }
    }
    true
}

fn local_type(method: &IrMethod, lv: &LocalVar) -> Option<IrType> {
    if let Some(t) = method.locals.get(lv) {
        return Some(t.clone());
    }
    // Parameters are not in `locals`.
    method
        .params
        .iter()
        .find(|p| p.slot == lv.slot && p.ir_type.bucket() == lv.bucket)
        .map(|p| crate::lift::normalize_storage_type(&p.ir_type))
}

/// `$t = V; ...; x = $t; ... uses of $t` → `x = V; ... uses of x`: the temp only carried the value
/// to a variable (`x = y = V`, `x = new T[n]; x[0] = ...`). `x` may be a local or stack register.
fn forward_temps_to_variables(method: &mut IrMethod) -> bool {
    let (defs, uses, home) = temp_census(method);
    let mut changed = false;
    let stack_regs = method.stack_regs.clone();
    for bi in 0..method.blocks.len() {
        let in_try = !method.blocks[bi].exception_edges.is_empty();
        let mut i = 0;
        while i < method.blocks[bi].stmts.len() {
            let b = &method.blocks[bi];
            let IrStmt::AssignTemp { id, ty, value } = &b.stmts[i] else {
                i += 1;
                continue;
            };
            let (id, ty, value) = (*id, ty.clone(), value.clone());
            if defs.get(&id) != Some(&1)
                || home.get(&id) != Some(&b.id)
                || matches!(value, IrExpr::Alloc(_))
            {
                i += 1;
                continue;
            }
            // The first plain copy `x = $t` after the definition.
            let mut target: Option<(usize, IrExpr)> = None;
            for (k, s) in b.stmts.iter().enumerate().skip(i + 1) {
                match s {
                    IrStmt::AssignLocal {
                        dst,
                        value: IrExpr::Temp(t, _),
                    } if *t == id => {
                        if local_type(method, dst).as_ref() == Some(&ty) {
                            target = Some((k, IrExpr::Local(*dst, ty.clone())));
                        }
                        break;
                    }
                    IrStmt::AssignStackReg {
                        reg,
                        value: IrExpr::Temp(t, _),
                        ..
                    } if *t == id => {
                        if stack_regs.get(reg) == Some(&ty) {
                            target = Some((k, IrExpr::StackReg(*reg, ty.clone())));
                        }
                        break;
                    }
                    _ => {}
                }
            }
            let Some((k, var)) = target else {
                i += 1;
                continue;
            };
            let var_loc = match &var {
                IrExpr::Local(lv, _) => Loc::Local(*lv),
                IrExpr::StackReg(r, _) => Loc::Stack(*r),
                _ => unreachable!(),
            };
            // The variable must not be read or written between the definition and the copy (it
            // now changes at the definition), nor written between the copy and any later use.
            let mut ok = true;
            for s in &b.stmts[i + 1..k] {
                let fx = stmt_effects(s);
                if fx.reads.contains(&var_loc) || fx.writes.contains(&var_loc) {
                    ok = false;
                    break;
                }
                if in_try && fx.throws {
                    ok = false;
                    break;
                }
            }
            if ok {
                let total = uses.get(&id).copied().unwrap_or(0);
                let mut seen_after = 0usize;
                let mut written_after = false;
                for s in &b.stmts[k + 1..] {
                    let n = count_in_stmt(s, id);
                    if n > 0 {
                        if written_after {
                            ok = false;
                            break;
                        }
                        seen_after += n;
                    }
                    if stmt_effects(s).writes.contains(&var_loc) {
                        written_after = true;
                    }
                }
                let nt = count_in_term(&b.terminator, id);
                if ok && nt > 0 {
                    if written_after {
                        ok = false;
                    }
                    seen_after += nt;
                }
                let before_copy: usize =
                    b.stmts[i + 1..k].iter().map(|s| count_in_stmt(s, id)).sum();
                if ok && before_copy + 1 + seen_after != total {
                    ok = false;
                }
            }
            if !ok {
                i += 1;
                continue;
            }
            let blk = &mut method.blocks[bi];
            blk.stmts[i] = match &var {
                IrExpr::Local(lv, _) => IrStmt::AssignLocal { dst: *lv, value },
                IrExpr::StackReg(r, t) => IrStmt::AssignStackReg {
                    reg: *r,
                    ty: t.clone(),
                    value,
                },
                _ => unreachable!(),
            };
            blk.stmts.remove(k);
            for s in blk.stmts.iter_mut().skip(i + 1) {
                replace_in_stmt(s, id, &var);
            }
            replace_in_term(&mut blk.terminator, id, &var);
            changed = true;
            i += 1;
        }
    }
    changed
}

/// Substitutes a temp's value at each of its uses when that is the same as evaluating it once:
/// a single use the value can move to, or several uses of a small read-only value (`$t = o;
/// $t.f = $t.f + 1` → `o.f = o.f + 1`, `a[i] -= 1`).
fn substitute_temps(method: &mut IrMethod) -> bool {
    let (defs, uses, home) = temp_census(method);
    let mut changed = false;
    for bi in 0..method.blocks.len() {
        let in_try = !method.blocks[bi].exception_edges.is_empty();
        let mut i = 0;
        while i < method.blocks[bi].stmts.len() {
            let b = &method.blocks[bi];
            let IrStmt::AssignTemp { id, value, .. } = &b.stmts[i] else {
                i += 1;
                continue;
            };
            let (id, value) = (*id, value.clone());
            let n_uses = uses.get(&id).copied().unwrap_or(0);
            if defs.get(&id) != Some(&1)
                || home.get(&id) != Some(&b.id)
                || n_uses == 0
                || matches!(value, IrExpr::Alloc(_))
            {
                i += 1;
                continue;
            }
            let vfx = effects_of(&value);
            let ok = if n_uses == 1 {
                check_uses(b, i, id, &mut |between, _, conditional| {
                    movable_past(&vfx, between, in_try, conditional)
                }) == Some(1)
            } else {
                let mut budget = 8;
                duplicable(&value, &mut budget)
                    && check_uses(b, i, id, &mut |between, first, conditional| {
                        if first {
                            movable_past(&vfx, between, in_try, conditional)
                        } else {
                            // A later copy re-reads what the first read; if the value may throw,
                            // the first must be unconditional so the throw stays where it was.
                            !between.clobbers(&vfx) && !(conditional && vfx.throws)
                        }
                    }) == Some(n_uses)
            };
            if !ok {
                i += 1;
                continue;
            }
            let blk = &mut method.blocks[bi];
            blk.stmts.remove(i);
            for s in blk.stmts.iter_mut().skip(i) {
                replace_in_stmt(s, id, &value);
            }
            replace_in_term(&mut blk.terminator, id, &value);
            changed = true;
        }
    }
    changed
}

/// The location a statement stores to, as an expression reading it back, when that read can be
/// repeated safely (its receiver, array and index are small read-only expressions).
fn store_read_back(s: &IrStmt) -> Option<(IrExpr, &IrExpr)> {
    let mut budget = 6;
    match s {
        IrStmt::PutStatic { field, value } => Some((
            IrExpr::GetStatic {
                field: field.clone(),
                ty: field_ir_type(&field.descriptor)?,
            },
            value,
        )),
        IrStmt::PutField {
            field,
            receiver,
            value,
        } if duplicable(receiver, &mut budget) => Some((
            IrExpr::GetField {
                field: field.clone(),
                receiver: Box::new(receiver.clone()),
                ty: field_ir_type(&field.descriptor)?,
            },
            value,
        )),
        IrStmt::ArrayStore {
            elem,
            array,
            index,
            value,
        } if duplicable(array, &mut budget) && duplicable(index, &mut budget) => Some((
            IrExpr::ArrayLoad {
                elem: elem.clone(),
                array: Box::new(array.clone()),
                index: Box::new(index.clone()),
            },
            value,
        )),
        _ => None,
    }
}

fn field_ir_type(desc: &str) -> Option<IrType> {
    let ft = lazarus_classfile::parse_field_descriptor(desc).ok()?;
    Some(crate::lift::normalize_storage_type(
        &IrType::from_field_type(&ft),
    ))
}

/// `$t = V; L = $t; ... uses of $t` → `L = V; ... uses read L` for a field, static or array
/// element `L` (locals and stack registers are handled by `forward_temps_to_variables`): the
/// temp was the value of an assignment expression (`f(x.n = v)`, `a = b.c = v`, `++x.n`).
fn reuse_stored_values(method: &mut IrMethod) -> bool {
    let (defs, uses, home) = temp_census(method);
    let mut changed = false;
    for bi in 0..method.blocks.len() {
        let in_try = !method.blocks[bi].exception_edges.is_empty();
        let mut i = 0;
        while i < method.blocks[bi].stmts.len() {
            let b = &method.blocks[bi];
            let IrStmt::AssignTemp { id, ty, value } = &b.stmts[i] else {
                i += 1;
                continue;
            };
            let (id, ty, value) = (*id, ty.clone(), value.clone());
            let n_uses = uses.get(&id).copied().unwrap_or(0);
            if defs.get(&id) != Some(&1)
                || home.get(&id) != Some(&b.id)
                || n_uses < 2
                || matches!(value, IrExpr::Alloc(_))
            {
                i += 1;
                continue;
            }
            // The first statement using the temp must store exactly it.
            let Some(k) = (i + 1..b.stmts.len()).find(|&k| count_in_stmt(&b.stmts[k], id) > 0)
            else {
                i += 1;
                continue;
            };
            let Some((read_back, stored)) = store_read_back(&b.stmts[k]) else {
                i += 1;
                continue;
            };
            if !matches!(stored, IrExpr::Temp(t, _) if *t == id)
                || count_in_stmt(&b.stmts[k], id) != 1
                || read_back.ty() != ty
            {
                i += 1;
                continue;
            }
            let vfx = effects_of(&value);
            // Reading back what was just stored cannot throw: the store succeeded.
            let mut rfx = effects_of(&read_back);
            rfx.throws = false;
            let store_loc: Vec<Loc> = stmt_effects(&b.stmts[k]).writes;
            let mut seen = 0usize;
            let ok = check_uses(b, i, id, &mut |between, first, conditional| {
                seen += 1;
                if first {
                    movable_past(&vfx, between, in_try, conditional)
                } else {
                    // `between` covers the store itself, which must not count as clobbering.
                    let mut after = between.clone();
                    after.writes.retain(|w| !store_loc.contains(w) || false);
                    !after.clobbers(&rfx) && !store_loc.iter().any(|l| after.writes.contains(l))
                }
            }) == Some(n_uses);
            if !ok || seen != n_uses {
                i += 1;
                continue;
            }
            // `between` for later uses includes the store; recheck that nothing after the store
            // writes the location or what the read-back reads.
            let mut after_store = Effects::default();
            let mut clean = true;
            for s in &b.stmts[k + 1..] {
                if count_in_stmt(s, id) > 0 {
                    let mut walk_ok = true;
                    let start = after_store.clone();
                    let mut visit = |before: &Effects, _c: bool| {
                        let mut all = start.clone();
                        all.merge(before.clone());
                        if all.clobbers(&rfx) || all.writes.iter().any(|w| store_loc.contains(w)) {
                            walk_ok = false;
                        }
                        walk_ok
                    };
                    let mut walk = OccurrenceWalk {
                        id,
                        before: Effects::default(),
                        conditional: 0,
                        visit: &mut visit,
                        ok: true,
                    };
                    walk.stmt(s);
                    if !walk_ok {
                        clean = false;
                        break;
                    }
                }
                after_store.merge(stmt_effects(s));
            }
            if clean && count_in_term(&b.terminator, id) > 0 {
                let start = after_store.clone();
                let mut walk_ok = true;
                let mut visit = |before: &Effects, _c: bool| {
                    let mut all = start.clone();
                    all.merge(before.clone());
                    if all.clobbers(&rfx) || all.writes.iter().any(|w| store_loc.contains(w)) {
                        walk_ok = false;
                    }
                    walk_ok
                };
                let mut walk = OccurrenceWalk {
                    id,
                    before: Effects::default(),
                    conditional: 0,
                    visit: &mut visit,
                    ok: true,
                };
                walk.term(&b.terminator);
                clean = walk_ok;
            }
            if !clean {
                i += 1;
                continue;
            }
            let blk = &mut method.blocks[bi];
            replace_in_stmt(&mut blk.stmts[k], id, &value);
            for s in blk.stmts.iter_mut().skip(k + 1) {
                replace_in_stmt(s, id, &read_back);
            }
            replace_in_term(&mut blk.terminator, id, &read_back);
            blk.stmts.remove(i);
            changed = true;
        }
    }
    changed
}

/// `delta` when `e` is `Temp(id) + delta` (or `- delta`) on ints with delta ±1.
fn temp_inc_delta(e: &IrExpr, id: u32) -> Option<i32> {
    let IrExpr::BinOp { op, lhs, rhs, .. } = e else {
        return None;
    };
    let d = match (op, lhs.as_ref(), rhs.as_ref()) {
        (BinOp::IAdd, IrExpr::Temp(t, _), IrExpr::IntConst(c))
        | (BinOp::IAdd, IrExpr::IntConst(c), IrExpr::Temp(t, _))
            if *t == id =>
        {
            *c
        }
        (BinOp::ISub, IrExpr::Temp(t, _), IrExpr::IntConst(c)) if *t == id => -*c,
        _ => return None,
    };
    (d == 1 || d == -1).then_some(d)
}

/// `$t = x; x = $t + 1; ... use($t)` → `... use(x++)` for an int local, static or field (with a
/// small read-only receiver): `a[n++] = v`, `return count--`.
fn fold_temp_post_increments(method: &mut IrMethod) -> bool {
    let (defs, uses, home) = temp_census(method);
    let mut changed = false;
    for bi in 0..method.blocks.len() {
        let in_try = !method.blocks[bi].exception_edges.is_empty();
        let mut i = 0;
        while i < method.blocks[bi].stmts.len() {
            let b = &method.blocks[bi];
            let IrStmt::AssignTemp { id, value, .. } = &b.stmts[i] else {
                i += 1;
                continue;
            };
            let (id, value) = (*id, value.clone());
            if defs.get(&id) != Some(&1)
                || home.get(&id) != Some(&b.id)
                || uses.get(&id) != Some(&2)
            {
                i += 1;
                continue;
            }
            let Some(k) = (i + 1..b.stmts.len()).find(|&k| count_in_stmt(&b.stmts[k], id) > 0)
            else {
                i += 1;
                continue;
            };
            let mut budget = 6;
            let post = match (&value, &b.stmts[k]) {
                (IrExpr::Local(lv, IrType::Int), IrStmt::AssignLocal { dst, value: v })
                    if dst == lv =>
                {
                    temp_inc_delta(v, id).map(|delta| IrExpr::PostIncLocal { var: *lv, delta })
                }
                (
                    IrExpr::GetStatic {
                        field,
                        ty: IrType::Int,
                    },
                    IrStmt::PutStatic {
                        field: f2,
                        value: v,
                    },
                ) if field == f2 && field.descriptor == "I" => {
                    temp_inc_delta(v, id).map(|delta| IrExpr::PostIncStatic {
                        field: field.clone(),
                        delta,
                    })
                }
                (
                    IrExpr::GetField {
                        field,
                        receiver,
                        ty: IrType::Int,
                    },
                    IrStmt::PutField {
                        field: f2,
                        receiver: r2,
                        value: v,
                    },
                ) if field == f2
                    && field.descriptor == "I"
                    && receiver.as_ref() == r2
                    && duplicable(receiver, &mut budget) =>
                {
                    temp_inc_delta(v, id).map(|delta| IrExpr::PostIncField {
                        receiver: receiver.clone(),
                        field: field.clone(),
                        delta,
                    })
                }
                _ => None,
            };
            let Some(post) = post else {
                i += 1;
                continue;
            };
            if count_in_stmt(&b.stmts[k], id) != 1 {
                i += 1;
                continue;
            }
            // The read and the write both move to the remaining use: nothing between the read
            // and that use (other than the increment itself) may touch the variable.
            // `x++` does two things that move separately: the read of `x` (from the temp's
            // definition to the use) and the write (from the store to the use).
            let loc = match &post {
                IrExpr::PostIncLocal { var, .. } => Loc::Local(*var),
                IrExpr::PostIncStatic { field, .. } => {
                    Loc::Static(field.owner.clone(), field.name.clone())
                }
                IrExpr::PostIncField { field, .. } => {
                    Loc::Field(field.owner.clone(), field.name.clone())
                }
                _ => unreachable!(),
            };
            let heap = !matches!(loc, Loc::Local(_));
            let read_throws = matches!(&post, IrExpr::PostIncField { receiver, .. } if !matches!(receiver.as_ref(), IrExpr::This(_)));
            let receiver_fx = match &post {
                IrExpr::PostIncField { receiver, .. } => effects_of(receiver),
                _ => Effects::default(),
            };
            let mut stripped = b.clone();
            stripped.stmts.remove(k);
            // Read side: nothing between the read and the use may write `x` (or the receiver),
            // and a read that may throw keeps its order with anything observable.
            let read_ok = check_uses(&stripped, i, id, &mut |between, _, conditional| {
                !conditional
                    && !between.writes.contains(&loc)
                    && !(heap && between.calls)
                    && !between.clobbers(&receiver_fx)
                    && !(read_throws
                        && (between.calls
                            || between.writes_heap()
                            || between.throws
                            || in_try && !between.writes.is_empty()))
            }) == Some(1);
            // Write side: nothing between the store and the use may read `x` or be observable.
            let write_ok = read_ok
                && check_uses(b, k, id, &mut |between, _, _| {
                    !between.reads.contains(&loc)
                        && !(heap && (between.calls || between.throws || between.writes_heap()))
                        && !(!heap && in_try && between.throws)
                }) == Some(1);
            let ok = read_ok && write_ok;
            if !ok {
                i += 1;
                continue;
            }
            let blk = &mut method.blocks[bi];
            blk.stmts.remove(k);
            for s in blk.stmts.iter_mut().skip(i + 1) {
                replace_in_stmt(s, id, &post);
            }
            replace_in_term(&mut blk.terminator, id, &post);
            blk.stmts.remove(i);
            changed = true;
        }
    }
    changed
}

/// Runs the temp eliminations to a fixed point. Returns whether anything changed.
pub fn eliminate_temps(method: &mut IrMethod) -> bool {
    let mut any = false;
    for _ in 0..8 {
        let mut changed = localize_stack_regs(method);
        changed |= fold_temp_post_increments(method);
        changed |= sink_local_updates(method);
        changed |= forward_temps_to_variables(method);
        changed |= reuse_stored_values(method);
        changed |= substitute_temps(method);
        changed |= inline_adjacent_single_use_locals(method);
        changed |= substitute_this_copies(method);
        changed |= substitute_param_copies(method);
        if !changed {
            break;
        }
        any = true;
    }
    any
}

fn stack_reads_in_expr(e: &IrExpr, out: &mut Vec<StackReg>) {
    visit_exprs(e, &mut |x| {
        if let IrExpr::StackReg(r, _) = x {
            out.push(*r);
        }
    });
}

fn stack_reads_in_stmt(s: &IrStmt) -> Vec<StackReg> {
    let mut out = Vec::new();
    for e in stmt_exprs(s) {
        stack_reads_in_expr(e, &mut out);
    }
    out
}

fn stack_reads_in_term(t: &IrTerminator) -> Vec<StackReg> {
    let mut out = Vec::new();
    match t {
        IrTerminator::CondBranch { cond, .. } => visit_cond_exprs(cond, &mut |x| {
            if let IrExpr::StackReg(r, _) = x {
                out.push(*r);
            }
        }),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => stack_reads_in_expr(expr, &mut out),
        _ => {}
    }
    out
}

fn replace_stack_in_expr(e: &mut IrExpr, reg: StackReg, with: &IrExpr) {
    if matches!(e, IrExpr::StackReg(r, _) if *r == reg) {
        *e = with.clone();
        return;
    }
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            replace_stack_in_expr(lhs, reg, with);
            replace_stack_in_expr(rhs, reg, with);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        } => replace_stack_in_expr(operand, reg, with),
        IrExpr::ArrayLoad { array, index, .. } => {
            replace_stack_in_expr(array, reg, with);
            replace_stack_in_expr(index, reg, with);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                replace_stack_in_expr(r, reg, with);
            }
            for a in args {
                replace_stack_in_expr(a, reg, with);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::StringConcat(args)
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. } => {
            for a in args {
                replace_stack_in_expr(a, reg, with);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            replace_stack_in_cond(cond, reg, with);
            replace_stack_in_expr(then_expr, reg, with);
            replace_stack_in_expr(else_expr, reg, with);
        }
        _ => {}
    }
}

fn replace_stack_in_cond(c: &mut IrCondition, reg: StackReg, with: &IrExpr) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            replace_stack_in_expr(lhs, reg, with);
            replace_stack_in_expr(rhs, reg, with);
        }
        IrCondition::IsNull { expr, .. } => replace_stack_in_expr(expr, reg, with),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            replace_stack_in_cond(a, reg, with);
            replace_stack_in_cond(b, reg, with);
        }
    }
}

fn replace_stack_in_stmt(s: &mut IrStmt, reg: StackReg, with: &IrExpr) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => replace_stack_in_expr(value, reg, with),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            replace_stack_in_expr(array, reg, with);
            replace_stack_in_expr(index, reg, with);
            replace_stack_in_expr(value, reg, with);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            replace_stack_in_expr(receiver, reg, with);
            replace_stack_in_expr(value, reg, with);
        }
    }
}

fn replace_stack_in_term(t: &mut IrTerminator, reg: StackReg, with: &IrExpr) {
    match t {
        IrTerminator::CondBranch { cond, .. } => replace_stack_in_cond(cond, reg, with),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => replace_stack_in_expr(expr, reg, with),
        _ => {}
    }
}

/// Stack registers live on entry to each block. Handlers start with only the caught exception on
/// the operand stack (in the slot-0 reference register, defined implicitly at handler entry), so
/// no register value ever flows along an exception edge.
fn stack_liveness(method: &IrMethod) -> HashMap<u32, Vec<StackReg>> {
    let ex_reg = StackReg {
        slot: 0,
        bucket: crate::types::TypeBucket::Ref,
    };
    let mut gen_kill: HashMap<u32, (Vec<StackReg>, Vec<StackReg>)> = HashMap::new();
    for b in &method.blocks {
        let mut gen_: Vec<StackReg> = Vec::new();
        let mut kill: Vec<StackReg> = Vec::new();
        if b.is_handler_entry {
            kill.push(ex_reg);
        }
        for s in &b.stmts {
            for r in stack_reads_in_stmt(s) {
                if !kill.contains(&r) && !gen_.contains(&r) {
                    gen_.push(r);
                }
            }
            if let IrStmt::AssignStackReg { reg, .. } = s
                && !kill.contains(reg)
            {
                kill.push(*reg);
            }
        }
        for r in stack_reads_in_term(&b.terminator) {
            if !kill.contains(&r) && !gen_.contains(&r) {
                gen_.push(r);
            }
        }
        gen_kill.insert(b.id, (gen_, kill));
    }
    let mut live_in: HashMap<u32, Vec<StackReg>> =
        method.blocks.iter().map(|b| (b.id, Vec::new())).collect();
    loop {
        let mut changed = false;
        for b in method.blocks.iter().rev() {
            let mut out: Vec<StackReg> = Vec::new();
            for s in b.terminator.successors() {
                if let Some(li) = live_in.get(&s) {
                    for r in li {
                        if !out.contains(r) {
                            out.push(*r);
                        }
                    }
                }
            }
            let (gen_, kill) = &gen_kill[&b.id];
            let mut inn = gen_.clone();
            for r in out {
                if !kill.contains(&r) && !inn.contains(&r) {
                    inn.push(r);
                }
            }
            let cur = live_in.get_mut(&b.id).unwrap();
            if inn.len() != cur.len() {
                *cur = inn;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    live_in
}

/// Turns each stack-register value that is assigned and used up inside one block into a temp, so
/// the temp folds apply to it (`$s1 = sp; sp = $s1 + 1; a[$s1] = v` is `a[sp++] = v` too).
pub fn localize_stack_regs(method: &mut IrMethod) -> bool {
    let live_in = stack_liveness(method);
    let mut next_temp = 0u32;
    for b in &method.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignTemp { id, .. } = s {
                next_temp = next_temp.max(*id + 1);
            }
            for e in stmt_exprs(s) {
                visit_exprs(e, &mut |x| {
                    if let IrExpr::Temp(t, _) = x {
                        next_temp = next_temp.max(*t + 1);
                    }
                });
            }
        }
    }
    let mut changed = false;
    for bi in 0..method.blocks.len() {
        let live_out: Vec<StackReg> = method.blocks[bi]
            .terminator
            .successors()
            .iter()
            .filter_map(|s| live_in.get(s))
            .flatten()
            .copied()
            .collect();
        let mut i = 0;
        while i < method.blocks[bi].stmts.len() {
            let IrStmt::AssignStackReg { reg, ty, value } = &method.blocks[bi].stmts[i] else {
                i += 1;
                continue;
            };
            let (reg, ty, value) = (*reg, ty.clone(), value.clone());
            let b = &method.blocks[bi];
            let next_def = (i + 1..b.stmts.len()).find(
                |&k| matches!(&b.stmts[k], IrStmt::AssignStackReg { reg: r, .. } if *r == reg),
            );
            if next_def.is_none() && live_out.contains(&reg) {
                i += 1;
                continue;
            }
            // An object still waiting for its constructor call (`new X` and `X.<init>` split by
            // the lifter) stays where the constructor folds look for it.
            let end = next_def.unwrap_or(b.stmts.len());
            let inits_later = b.stmts[i + 1..end].iter().any(|s| {
                stmt_exprs(s).into_iter().any(|e| {
                    let mut hit = false;
                    visit_exprs(e, &mut |x| {
                        if let IrExpr::Invoke {
                            method,
                            receiver: Some(r),
                            ..
                        } = x
                            && method.name == "<init>"
                            && matches!(r.as_ref(), IrExpr::StackReg(rr, _) if *rr == reg)
                        {
                            hit = true;
                        }
                    });
                    hit
                })
            });
            let alloc_copy = matches!(&value, IrExpr::Temp(t, _) if b.stmts.iter().any(|s| matches!(s, IrStmt::AssignTemp { id, value: IrExpr::Alloc(_), .. } if id == t)));
            if inits_later || alloc_copy || matches!(value, IrExpr::Alloc(_)) {
                i += 1;
                continue;
            }
            let id = next_temp;
            next_temp += 1;
            let t = IrExpr::Temp(id, ty.clone());
            let blk = &mut method.blocks[bi];
            blk.stmts[i] = IrStmt::AssignTemp { id, ty, value };
            let end = next_def.unwrap_or(blk.stmts.len());
            for s in blk.stmts[i + 1..end].iter_mut() {
                replace_stack_in_stmt(s, reg, &t);
            }
            if let Some(k) = next_def {
                // The next definition's own value still reads this one.
                if let IrStmt::AssignStackReg { value, .. } = &mut blk.stmts[k] {
                    replace_stack_in_expr(value, reg, &t);
                }
            } else {
                replace_stack_in_term(&mut blk.terminator, reg, &t);
            }
            changed = true;
            i += 1;
        }
    }
    changed
}

/// `$t = x; x = f($t); ...uses of $t` → `...uses of x; x = f(x)` for a local `x`: the temp kept
/// the old value of a variable updated before its uses (`a[i++] += v`), so the update can wait
/// until after them instead, when nothing in between touches the variable.
fn sink_local_updates(method: &mut IrMethod) -> bool {
    let (defs, uses, home) = temp_census(method);
    let mut changed = false;
    for bi in 0..method.blocks.len() {
        let in_try = !method.blocks[bi].exception_edges.is_empty();
        let mut i = 0;
        while i < method.blocks[bi].stmts.len() {
            let b = &method.blocks[bi];
            let IrStmt::AssignTemp {
                id,
                value: IrExpr::Local(lv, lty),
                ..
            } = &b.stmts[i]
            else {
                i += 1;
                continue;
            };
            let (id, lv, lty) = (*id, *lv, lty.clone());
            if defs.get(&id) != Some(&1)
                || home.get(&id) != Some(&b.id)
                || uses.get(&id).copied().unwrap_or(0) < 2
            {
                i += 1;
                continue;
            }
            if count_in_term(&b.terminator, id) > 0 {
                i += 1;
                continue;
            }
            let loc = Loc::Local(lv);
            // The update: the first statement after the copy that writes the variable, which must
            // be a plain assignment to it (`x = x + 1` from `iinc`, or `x = $t + 1`).
            let Some(k) =
                (i + 1..b.stmts.len()).find(|&k| stmt_effects(&b.stmts[k]).writes.contains(&loc))
            else {
                i += 1;
                continue;
            };
            let IrStmt::AssignLocal { dst, value: upd } = &b.stmts[k] else {
                i += 1;
                continue;
            };
            if *dst != lv || !effects_of(upd).writes.is_empty() {
                i += 1;
                continue;
            }
            let last = (k + 1..b.stmts.len())
                .rev()
                .find(|&j| count_in_stmt(&b.stmts[j], id) > 0);
            let Some(last) = last else {
                i += 1;
                continue;
            };
            let total: usize = b.stmts.iter().map(|s| count_in_stmt(s, id)).sum();
            if total != uses.get(&id).copied().unwrap_or(0) {
                i += 1;
                continue;
            }
            let quiet_before = b.stmts[i + 1..k]
                .iter()
                .all(|s| !stmt_effects(s).writes.contains(&loc));
            let quiet_after = b.stmts[k + 1..=last].iter().all(|s| {
                let fx = stmt_effects(s);
                !fx.reads.contains(&loc)
                    && !fx.writes.contains(&loc)
                    && !(in_try && (fx.throws || fx.calls))
            });
            if !quiet_before || !quiet_after {
                i += 1;
                continue;
            }
            let var = IrExpr::Local(lv, lty);
            let blk = &mut method.blocks[bi];
            let mut update = blk.stmts.remove(k);
            if let IrStmt::AssignLocal { value, .. } = &mut update {
                replace_in_expr(value, id, &var);
            }
            // `last` shifted down by one with the update removed.
            blk.stmts.insert(last, update);
            for s in blk.stmts.iter_mut().skip(i + 1) {
                replace_in_stmt(s, id, &var);
            }
            blk.stmts.remove(i);
            changed = true;
        }
    }
    changed
}

/// Calls `f` on `e` and every expression inside it.
pub fn visit_exprs_pub(e: &IrExpr, f: &mut dyn FnMut(&IrExpr)) {
    visit_exprs(e, f);
}

pub fn visit_exprs_mut(e: &mut IrExpr, f: &mut dyn FnMut(&mut IrExpr)) {
    f(e);
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            visit_exprs_mut(lhs, f);
            visit_exprs_mut(rhs, f);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        } => visit_exprs_mut(operand, f),
        IrExpr::ArrayLoad { array, index, .. } => {
            visit_exprs_mut(array, f);
            visit_exprs_mut(index, f);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                visit_exprs_mut(r, f);
            }
            for a in args {
                visit_exprs_mut(a, f);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::StringConcat(args)
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. } => {
            for a in args {
                visit_exprs_mut(a, f);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            visit_cond_exprs_mut(cond, f);
            visit_exprs_mut(then_expr, f);
            visit_exprs_mut(else_expr, f);
        }
        _ => {}
    }
}

fn visit_cond_exprs_mut(c: &mut IrCondition, f: &mut dyn FnMut(&mut IrExpr)) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            visit_exprs_mut(lhs, f);
            visit_exprs_mut(rhs, f);
        }
        IrCondition::IsNull { expr, .. } => visit_exprs_mut(expr, f),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            visit_cond_exprs_mut(a, f);
            visit_cond_exprs_mut(b, f);
        }
    }
}

pub fn stmt_exprs_mut(s: &mut IrStmt) -> Vec<&mut IrExpr> {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => vec![value],
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => vec![array, index, value],
        IrStmt::PutField {
            receiver, value, ..
        } => vec![receiver, value],
    }
}

pub(crate) fn term_visit(t: &IrTerminator, f: &mut dyn FnMut(&IrExpr)) {
    match t {
        IrTerminator::CondBranch { cond, .. } => visit_cond_exprs(cond, f),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => visit_exprs(expr, f),
        _ => {}
    }
}

pub fn term_visit_mut(t: &mut IrTerminator, f: &mut dyn FnMut(&mut IrExpr)) {
    match t {
        IrTerminator::CondBranch { cond, .. } => visit_cond_exprs_mut(cond, f),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => visit_exprs_mut(expr, f),
        _ => {}
    }
}

/// `x = this; ... use(x)` → `use(this)` wherever every assignment of `x` that can reach the read is
/// `x = this` (javac's copy of the lock in `synchronized (this)`, even when its slot is reused for
/// another variable elsewhere): such a read is `this`, which never changes.
fn substitute_this_copies(method: &mut IrMethod) -> bool {
    if method.is_static {
        return false;
    }
    let params: HashSet<u16> = method.params.iter().map(|p| p.slot).collect();
    let mut candidates: Vec<(LocalVar, IrExpr)> = Vec::new();
    let mut inc: HashSet<LocalVar> = HashSet::new();
    for b in &method.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignLocal {
                dst,
                value: this @ IrExpr::This(_),
            } = s
                && !candidates.iter().any(|(l, _)| l == dst)
            {
                candidates.push((*dst, this.clone()));
            }
            for e in stmt_exprs(s) {
                visit_exprs(e, &mut |x| {
                    if let IrExpr::PostIncLocal { var, .. } = x {
                        inc.insert(*var);
                    }
                });
            }
        }
    }
    candidates.retain(|(lv, _)| !inc.contains(lv) && !params.contains(&lv.slot) && lv.slot != 0);
    let mut changed = false;
    for (lv, this) in candidates {
        changed |= substitute_copy_reads(method, lv, &this);
    }
    changed
}

/// Locals an increment expression (`x++`) writes, in statements and branch conditions.
fn incremented_locals(method: &IrMethod) -> HashSet<LocalVar> {
    let mut inc = HashSet::new();
    let mut note = |x: &IrExpr| {
        if let IrExpr::PostIncLocal { var, .. } = x {
            inc.insert(*var);
        }
    };
    for b in &method.blocks {
        for s in &b.stmts {
            for e in stmt_exprs(s) {
                visit_exprs(e, &mut note);
            }
        }
        term_visit(&b.terminator, &mut |e| visit_exprs(e, &mut note));
    }
    inc
}

/// `x = p; ... use(x)` → `use(p)` for a parameter `p` the method never assigns, wherever every
/// assignment of `x` that can reach the read is `x = p`, when `x`'s name says nothing (`var1`).
/// The obfuscator copies arguments into locals and writes through the copy (`Object[] var1 =
/// arg0; var1[1] = v;`); once the array is a struct, TypeScript ties a null check of
/// `arg0.field_1` to `arg0` and does not see `var1.field_1 = v` change it, so a later check
/// narrows the field to `never`.
fn substitute_param_copies(method: &mut IrMethod) -> bool {
    let params: HashSet<u16> = method.params.iter().map(|p| p.slot).collect();
    if params.is_empty() {
        return false;
    }
    let mut assigned: HashSet<u16> = incremented_locals(method).iter().map(|l| l.slot).collect();
    let mut candidates: Vec<(LocalVar, IrExpr)> = Vec::new();
    for b in &method.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignLocal { dst, value } = s {
                assigned.insert(dst.slot);
                if let IrExpr::Local(src, _) = value
                    && params.contains(&src.slot)
                    && !candidates.iter().any(|(l, _)| l == dst)
                {
                    candidates.push((*dst, value.clone()));
                }
            }
        }
    }
    candidates.retain(|(lv, src)| {
        let IrExpr::Local(src, _) = src else {
            return false;
        };
        !params.contains(&lv.slot)
            && !assigned.contains(&src.slot)
            && has_placeholder_name(method, lv)
    });
    // A copy of a copy: substitute in order, so `y = x` sees `x` as the parameter next round.
    let mut changed = false;
    for (lv, src) in candidates {
        changed |= substitute_copy_reads(method, lv, &src);
    }
    changed
}

/// Which kinds of assignment of one local may reach a point.
#[derive(Clone, Copy, PartialEq, Default)]
struct Reach {
    this: bool,
    other: bool,
}

impl Reach {
    fn join(&mut self, o: Reach) -> bool {
        let before = *self;
        self.this |= o.this;
        self.other |= o.other;
        *self != before
    }
}

/// Replaces the reads of `lv` that only `lv = source` can reach with `source`, a value that never
/// changes in the method (`this`, or a parameter it never assigns). `Reach::this` stands for
/// `lv = source`.
fn substitute_copy_reads(method: &mut IrMethod, lv: LocalVar, source: &IrExpr) -> bool {
    // `lv++` reads and writes `lv` in one expression, which the reaching assignments below do not
    // see: after it, `lv` no longer holds `source`.
    if incremented_locals(method).contains(&lv) {
        return false;
    }
    let is_source = |value: &IrExpr| match (value, source) {
        (IrExpr::This(_), IrExpr::This(_)) => true,
        (IrExpr::Local(a, _), IrExpr::Local(b, _)) => a == b,
        _ => false,
    };
    let def_kind = |s: &IrStmt| -> Option<Reach> {
        match s {
            IrStmt::AssignLocal { dst, value } if *dst == lv => Some(Reach {
                this: is_source(value),
                other: !is_source(value),
            }),
            _ => None,
        }
    };
    let index: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let mut entry = vec![Reach::default(); method.blocks.len()];
    loop {
        let mut changed = false;
        for (bi, b) in method.blocks.iter().enumerate() {
            let mut cur = entry[bi];
            // A handler may run after any statement of the block.
            let mut any = entry[bi];
            for s in &b.stmts {
                if let Some(k) = def_kind(s) {
                    cur = k;
                    any.join(k);
                }
            }
            for succ in b.terminator.successors() {
                if let Some(&si) = index.get(&succ) {
                    changed |= entry[si].join(cur);
                }
            }
            for e in &b.exception_edges {
                if let Some(&si) = index.get(&e.handler_block) {
                    changed |= entry[si].join(any);
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut replaced = false;
    let mut this_still_read = false;
    for (bi, b) in method.blocks.iter_mut().enumerate() {
        let mut cur = entry[bi];
        let mut visit = |x: &mut IrExpr, cur: Reach| {
            if matches!(x, IrExpr::Local(l, _) if *l == lv) {
                if cur.this && !cur.other {
                    *x = source.clone();
                    replaced = true;
                } else if cur.this {
                    this_still_read = true;
                }
            }
        };
        for s in &mut b.stmts {
            // A statement reads before it assigns.
            let kind = def_kind(s);
            for e in stmt_exprs_mut(s) {
                visit_exprs_mut(e, &mut |x| visit(x, cur));
            }
            if let Some(k) = kind {
                cur = k;
            }
        }
        term_visit_mut(&mut b.terminator, &mut |x| visit(x, cur));
    }
    if replaced && !this_still_read {
        // No read sees `x = this` any more.
        for b in &mut method.blocks {
            b.stmts.retain(
                |s| !matches!(s, IrStmt::AssignLocal { dst, value } if *dst == lv && is_source(value)),
            );
        }
        let still_used = method.blocks.iter().any(|b| {
            b.stmts.iter().any(|s| {
                matches!(s, IrStmt::AssignLocal { dst, .. } if *dst == lv)
                    || stmt_exprs(s).iter().any(|e| {
                        let mut found = false;
                        visit_exprs(e, &mut |x| {
                            found |= matches!(x, IrExpr::Local(l, _) if *l == lv)
                        });
                        found
                    })
            })
        });
        if !still_used {
            method.locals.remove(&lv);
        }
    }
    replaced
}

/// Whether a local's name says nothing about it: none mapped, or a placeholder (`tmp2`, `var3`).
fn has_placeholder_name(method: &IrMethod, lv: &LocalVar) -> bool {
    let slot = method
        .slot_origins
        .get(&lv.slot)
        .copied()
        .unwrap_or(lv.slot);
    let Some(name) = method
        .slot_names
        .get(&lv.slot)
        .or_else(|| method.slot_names.get(&slot))
    else {
        return true;
    };
    is_placeholder_name(name)
}

/// A variable name that says nothing about it (`tmp2`, `var3`, `$t1`).
pub fn is_placeholder_name(name: &str) -> bool {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
    name.starts_with('$') || matches!(base, "tmp" | "temp" | "var" | "local" | "v" | "t")
}

/// `x = V; use(x)` → `use(V)` for a local whose one definition is followed directly by its one
/// use, in the next statement or the block's exit, when the variable carries the value one line
/// and names nothing that line does not show: it is returned or thrown right away
/// (`int sum = a + b; return sum;`), or its name is a placeholder (`tmp2`). A meaningful name
/// (`spot = new MapSpotAnim(..); spotanims.push(spot)`) stays. Evaluation order and exceptions
/// are checked as for temps; a local used anywhere further away keeps its name.
fn inline_adjacent_single_use_locals(method: &mut IrMethod) -> bool {
    let params: HashSet<LocalVar> = method
        .params
        .iter()
        .map(|p| LocalVar {
            slot: p.slot,
            bucket: p.ir_type.bucket(),
        })
        .collect();
    let mut defs: HashMap<LocalVar, usize> = HashMap::new();
    let mut uses: HashMap<LocalVar, usize> = HashMap::new();
    let mut next_temp = 0u32;
    for b in &method.blocks {
        let mut note = |x: &IrExpr| match x {
            IrExpr::Local(lv, _) => *uses.entry(*lv).or_default() += 1,
            // Reads and writes it: never inlined.
            IrExpr::PostIncLocal { var, .. } => *uses.entry(*var).or_default() += 2,
            IrExpr::Temp(t, _) => next_temp = next_temp.max(*t + 1),
            _ => {}
        };
        for s in &b.stmts {
            if let IrStmt::AssignLocal { dst, .. } = s {
                *defs.entry(*dst).or_default() += 1;
            }
            for e in stmt_exprs(s) {
                visit_exprs(e, &mut note);
            }
        }
        term_visit(&b.terminator, &mut note);
        for s in &b.stmts {
            if let IrStmt::AssignTemp { id, .. } = s {
                next_temp = next_temp.max(*id + 1);
            }
        }
    }
    let mut changed = false;
    for bi in 0..method.blocks.len() {
        let in_try = !method.blocks[bi].exception_edges.is_empty();
        let mut i = 0;
        while i < method.blocks[bi].stmts.len() {
            let b = &method.blocks[bi];
            let IrStmt::AssignLocal { dst: lv, value } = &b.stmts[i] else {
                i += 1;
                continue;
            };
            let (lv, value) = (*lv, value.clone());
            let candidate = defs.get(&lv) == Some(&1)
                && uses.get(&lv) == Some(&1)
                && !params.contains(&lv)
                // A handler's first store binds the caught exception (`catch (E e)`).
                && !(b.is_handler_entry && i == 0)
                && !matches!(value, IrExpr::Alloc(_) | IrExpr::StackReg(..));
            let returned_now = i + 1 == b.stmts.len()
                && matches!(
                    b.terminator,
                    IrTerminator::Return(Some(_)) | IrTerminator::Throw(_)
                );
            let candidate = candidate && (returned_now || has_placeholder_name(method, &lv));
            let ty = local_type(method, &lv);
            let (Some(ty), true) = (ty, candidate) else {
                i += 1;
                continue;
            };
            // Its one use, in the very next statement or the block's exit.
            let mut n_next = 0usize;
            let mut count =
                |x: &IrExpr| n_next += matches!(x, IrExpr::Local(l, _) if *l == lv) as usize;
            if i + 1 < b.stmts.len() {
                for e in stmt_exprs(&b.stmts[i + 1]) {
                    visit_exprs(e, &mut count);
                }
            } else {
                term_visit(&b.terminator, &mut count);
            }
            if n_next != 1 {
                i += 1;
                continue;
            }
            // Check the move as a temp's would be: on a copy where the local is temp `id`.
            let id = next_temp;
            let mut to_temp = |x: &mut IrExpr| {
                if matches!(x, IrExpr::Local(l, _) if *l == lv) {
                    *x = IrExpr::Temp(id, ty.clone());
                }
            };
            let mut trial = b.clone();
            trial.stmts[i] = IrStmt::AssignTemp {
                id,
                ty: ty.clone(),
                value: value.clone(),
            };
            if i + 1 < trial.stmts.len() {
                for e in stmt_exprs_mut(&mut trial.stmts[i + 1]) {
                    visit_exprs_mut(e, &mut to_temp);
                }
            } else {
                term_visit_mut(&mut trial.terminator, &mut to_temp);
            }
            let vfx = effects_of(&value);
            let ok = check_uses(&trial, i, id, &mut |between, _, conditional| {
                movable_past(&vfx, between, in_try, conditional)
            }) == Some(1);
            if !ok {
                i += 1;
                continue;
            }
            trial.stmts.remove(i);
            if i < trial.stmts.len() {
                replace_in_stmt(&mut trial.stmts[i], id, &value);
            } else {
                replace_in_term(&mut trial.terminator, id, &value);
            }
            method.blocks[bi] = trial;
            method.locals.remove(&lv);
            changed = true;
        }
    }
    changed
}

#[cfg(test)]
mod param_copy_tests {
    use std::collections::BTreeMap;

    use lazarus_classfile::{FieldType, MemberRef, ReturnType};

    use super::*;
    use crate::types::{IrParam, TypeBucket};

    fn slot(n: u16) -> LocalVar {
        LocalVar {
            slot: n,
            bucket: TypeBucket::Ref,
        }
    }

    fn obj(n: u16) -> IrExpr {
        IrExpr::Local(slot(n), IrType::Ref("S".to_string()))
    }

    fn field() -> MemberRef {
        MemberRef {
            owner: "S".to_string(),
            name: "f".to_string(),
            descriptor: "LS;".to_string(),
            is_interface: false,
        }
    }

    /// `static void a(S arg0, S v) { S var2 = arg0; var2.f = v; extra; return arg0.f; }`
    fn method(extra: Vec<IrStmt>) -> IrMethod {
        let mut stmts = vec![
            IrStmt::AssignLocal {
                dst: slot(2),
                value: obj(0),
            },
            IrStmt::PutField {
                field: field(),
                receiver: obj(2),
                value: obj(1),
            },
        ];
        stmts.extend(extra);
        let param = |n| IrParam {
            slot: n,
            field_type: FieldType::Object("S".to_string()),
            ir_type: IrType::Ref("S".to_string()),
        };
        IrMethod {
            class_name: "A".to_string(),
            method_name: "a".to_string(),
            descriptor: "(LS;LS;)LS;".to_string(),
            is_static: true,
            params: vec![param(0), param(1)],
            return_type: ReturnType::Type(FieldType::Object("S".to_string())),
            blocks: vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts,
                terminator: IrTerminator::Return(Some(IrExpr::GetField {
                    receiver: Box::new(obj(0)),
                    field: field(),
                    ty: IrType::Ref("S".to_string()),
                })),
                exception_edges: Vec::new(),
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: BTreeMap::from([(slot(2), IrType::Ref("S".to_string()))]),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        }
    }

    fn receiver(m: &IrMethod) -> Option<&IrExpr> {
        m.blocks[0].stmts.iter().find_map(|s| match s {
            IrStmt::PutField { receiver, .. } => Some(receiver),
            _ => None,
        })
    }

    #[test]
    fn writes_through_a_copy_of_an_argument_go_through_the_argument() {
        let mut m = method(Vec::new());
        assert!(substitute_param_copies(&mut m));
        assert_eq!(receiver(&m), Some(&obj(0)));
        assert!(
            !m.blocks[0]
                .stmts
                .iter()
                .any(|s| matches!(s, IrStmt::AssignLocal { .. })),
            "the copy stays"
        );
        assert!(!m.locals.contains_key(&slot(2)));
    }

    #[test]
    fn a_copy_that_is_incremented_keeps_its_copy() {
        // `int pos = off; buf[pos++] = b; return pos - off;` (751's UTF-8 encoder): after
        // `pos++`, `pos` is no longer `off`.
        let int = |n: u16| LocalVar {
            slot: n,
            bucket: TypeBucket::Int,
        };
        let read = |n| IrExpr::Local(int(n), IrType::Int);
        let mut m = method(Vec::new());
        m.blocks[0].stmts = vec![
            IrStmt::AssignLocal {
                dst: int(5),
                value: read(1),
            },
            IrStmt::ArrayStore {
                elem: ArrayElemType::Byte,
                array: obj(0),
                index: IrExpr::PostIncLocal {
                    var: int(5),
                    delta: 1,
                },
                value: IrExpr::IntConst(7),
            },
        ];
        m.blocks[0].terminator = IrTerminator::Return(Some(IrExpr::BinOp {
            op: BinOp::ISub,
            lhs: Box::new(read(5)),
            rhs: Box::new(read(1)),
            ty: IrType::Int,
        }));
        let before = m.clone();
        assert!(!substitute_param_copies(&mut m));
        assert_eq!(m, before);
    }

    #[test]
    fn a_reassigned_argument_or_a_named_copy_keeps_its_copy() {
        let mut m = method(vec![IrStmt::AssignLocal {
            dst: slot(0),
            value: obj(1),
        }]);
        assert!(!substitute_param_copies(&mut m));
        assert_eq!(receiver(&m), Some(&obj(2)));

        let mut m = method(Vec::new());
        m.slot_names.insert(2, "target".to_string());
        assert!(!substitute_param_copies(&mut m));
        assert_eq!(receiver(&m), Some(&obj(2)));
    }
}
