//! Loop-invariant field reads.
//!
//! A loop that makes no calls cannot be interrupted: no other code runs until it ends or throws
//! (in particular no other fiber, since only a call can wait). A field such a loop reads but never
//! writes therefore keeps one value through the loop, and is read once, into a temp, before it:
//!
//! - `this.f`, which cannot throw (`this` is never null), and
//! - a static field of the method's own class or of a class initialized up front, whose read runs
//!   nothing.
//!
//! Hand-written ports do this by hand (`const vx = this.vertexX;`); the engine does not always
//! manage it itself, as each read of a field is a property lookup.
//!
//! A loop is left as it is when anything in it could run other code: a call (a constructor, the
//! `toString` of a string concatenation, a monitor; not a pure JDK function such as `Math.sqrt`,
//! see `is_pure_jdk_call`) or an access to a class whose static
//! initializer runs on first use. Its inner loops are still considered on their own. A field is
//! never hoisted when the loop writes a field of that name, on any object or class.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use lazarus_cfg::StructuredStmt;
use lazarus_ir::temps::{visit_exprs_mut, visit_exprs_pub};
use lazarus_ir::{InvokeKind, IrCondition, IrExpr, IrStmt};

/// A JDK static method that only computes its result from its arguments: it runs no client code,
/// cannot wait and writes nothing the client can see (`Math.sqrt`, `Float.floatToRawIntBits`...).
/// A call to one is no barrier for the loop passes, which otherwise treat a call as anything.
pub(crate) fn is_pure_jdk_call(e: &IrExpr) -> bool {
    let IrExpr::Invoke {
        kind: InvokeKind::Static,
        method,
        ..
    } = e
    else {
        return false;
    };
    match method.owner.as_str() {
        "java/lang/Math" | "java/lang/StrictMath" => true,
        "java/lang/Float" => matches!(
            method.name.as_str(),
            "floatToRawIntBits"
                | "floatToIntBits"
                | "intBitsToFloat"
                | "isNaN"
                | "isInfinite"
                | "compare"
        ),
        "java/lang/Double" => matches!(
            method.name.as_str(),
            "doubleToRawLongBits"
                | "doubleToLongBits"
                | "longBitsToDouble"
                | "isNaN"
                | "isInfinite"
                | "compare"
        ),
        "java/lang/Integer" | "java/lang/Long" => matches!(
            method.name.as_str(),
            "bitCount"
                | "numberOfLeadingZeros"
                | "numberOfTrailingZeros"
                | "highestOneBit"
                | "lowestOneBit"
                | "reverse"
                | "reverseBytes"
                | "rotateLeft"
                | "rotateRight"
                | "signum"
                | "compare"
        ),
        _ => false,
    }
}

/// A field read that can be hoisted: `(static?, owner, name, descriptor)`.
type Key = (bool, String, String, String);

struct Env<'a> {
    this_class: &'a str,
    /// classes whose static initializer runs on first use
    lazy: &'a BTreeSet<String>,
    keep_loop_fields: &'a dyn Fn(&StructuredStmt) -> bool,
}

#[derive(Default)]
struct Scan {
    /// something in the loop could run other code
    barrier: bool,
    /// fields `(name, descriptor)` written in the loop
    written: HashSet<(String, String)>,
    /// candidate reads, each with one occurrence to copy as the hoisted read
    reads: BTreeMap<Key, IrExpr>,
}

/// Hoists the loop-invariant field reads of a structured method; returns how many reads were
/// hoisted. `is_constructor`: only loops after the `super(...)`/`this(...)` call are considered.
pub fn hoist_loop_invariant_fields(
    body: &mut Vec<StructuredStmt>,
    this_class: &str,
    lazy: &BTreeSet<String>,
    is_constructor: bool,
    keep_loop_fields: &dyn Fn(&StructuredStmt) -> bool,
) -> usize {
    let env = Env {
        this_class,
        lazy,
        keep_loop_fields,
    };
    // A state-machine fallback has its own blocks, which `max_temp` does not look into.
    let mut whole = Scan::default();
    env.scan_stmts(body, &mut whole);
    if whole.barrier && has_dispatch(body) {
        return 0;
    }
    let mut next_temp = max_temp(body).map_or(0, |t| t + 1);
    let mut count = 0;
    if is_constructor {
        let Some(at) = body.iter().position(is_constructor_call) else {
            return 0;
        };
        let mut tail = body.split_off(at + 1);
        env.hoist(&mut tail, &mut next_temp, &mut count);
        body.append(&mut tail);
    } else {
        env.hoist(body, &mut next_temp, &mut count);
    }
    count
}

/// Whether nothing in this statement can run other code: no call (but a pure JDK function), no
/// monitor, no access to a class initialized on first use (see the module comment).
pub(crate) fn is_quiet(s: &StructuredStmt, this_class: &str, lazy: &BTreeSet<String>) -> bool {
    let env = Env {
        this_class,
        lazy,
        keep_loop_fields: &|_| false,
    };
    let mut scan = Scan::default();
    env.scan_stmts(std::slice::from_ref(s), &mut scan);
    !scan.barrier
}

pub(crate) fn has_dispatch(stmts: &[StructuredStmt]) -> bool {
    stmts.iter().any(|s| match s {
        StructuredStmt::Dispatch { .. } => true,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => has_dispatch(then_body) || has_dispatch(else_body),
        StructuredStmt::While { body, .. }
        | StructuredStmt::For { body, .. }
        | StructuredStmt::DoWhile { body, .. }
        | StructuredStmt::Loop { body }
        | StructuredStmt::Block(body) => has_dispatch(body),
        StructuredStmt::Switch { cases, default, .. } => {
            cases.iter().any(|(_, b)| has_dispatch(b)) || has_dispatch(default)
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            has_dispatch(try_body) || catches.iter().any(|c| has_dispatch(&c.body))
        }
        StructuredStmt::Labeled { body, .. } => has_dispatch(std::slice::from_ref(&**body)),
        _ => false,
    })
}

pub(crate) fn is_constructor_call(s: &StructuredStmt) -> bool {
    matches!(
        s,
        StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke { method, receiver: Some(r), .. }))
            if method.name == "<init>" && matches!(**r, IrExpr::This(_))
    )
}

fn is_loop(s: &StructuredStmt) -> bool {
    match s {
        StructuredStmt::While { .. }
        | StructuredStmt::For { .. }
        | StructuredStmt::DoWhile { .. }
        | StructuredStmt::Loop { .. } => true,
        StructuredStmt::Labeled { body, .. } => is_loop(body),
        _ => false,
    }
}

impl Env<'_> {
    fn hoist(&self, stmts: &mut Vec<StructuredStmt>, next_temp: &mut u32, count: &mut usize) {
        let mut i = 0;
        while i < stmts.len() {
            if is_loop(&stmts[i]) {
                let mut scan = Scan::default();
                self.scan_stmts(std::slice::from_ref(&stmts[i]), &mut scan);
                if !scan.barrier {
                    // Nothing in it can run other code; its inner loops read no more than it does.
                    let mut map: BTreeMap<Key, IrExpr> = BTreeMap::new();
                    let mut pre = Vec::new();
                    for (key, read) in scan.reads {
                        if scan.written.contains(&(key.2.clone(), key.3.clone())) {
                            continue;
                        }
                        let id = *next_temp;
                        *next_temp += 1;
                        let ty = read.ty();
                        map.insert(key, IrExpr::Temp(id, ty.clone()));
                        pre.push(StructuredStmt::Ir(IrStmt::AssignTemp {
                            id,
                            ty,
                            value: read,
                        }));
                    }
                    if !pre.is_empty() {
                        replace_in_stmt(&mut stmts[i], &map);
                        *count += pre.len();
                        let n = pre.len();
                        stmts.splice(i..i, pre);
                        i += n;
                    }
                    i += 1;
                    continue;
                }
            }
            for_each_child_body(&mut stmts[i], &mut |b| self.hoist(b, next_temp, count));
            i += 1;
        }
    }

    fn lazy_elsewhere(&self, class: &str) -> bool {
        class != self.this_class && self.lazy.contains(class)
    }

    fn scan_expr(&self, e: &IrExpr, s: &mut Scan) {
        visit_exprs_pub(e, &mut |x| match x {
            IrExpr::GetStatic { field, .. } => {
                if self.lazy_elsewhere(&field.owner) {
                    s.barrier = true;
                } else {
                    let key = (
                        true,
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    s.reads.entry(key).or_insert_with(|| x.clone());
                }
            }
            IrExpr::GetField {
                field, receiver, ..
            } if matches!(**receiver, IrExpr::This(_)) => {
                let key = (
                    false,
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                );
                s.reads.entry(key).or_insert_with(|| x.clone());
            }
            IrExpr::PostIncField { field, .. } => {
                s.written
                    .insert((field.name.clone(), field.descriptor.clone()));
            }
            IrExpr::PostIncStatic { field, .. } => {
                if self.lazy_elsewhere(&field.owner) {
                    s.barrier = true;
                }
                s.written
                    .insert((field.name.clone(), field.descriptor.clone()));
            }
            e if is_pure_jdk_call(e) => {}
            IrExpr::Invoke { .. }
            | IrExpr::NewExternal { .. }
            | IrExpr::NewObject { .. }
            | IrExpr::Alloc(_)
            | IrExpr::StringConcat(_) => s.barrier = true,
            _ => {}
        });
    }

    fn scan_cond(&self, c: &IrCondition, s: &mut Scan) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                self.scan_expr(lhs, s);
                self.scan_expr(rhs, s);
            }
            IrCondition::IsNull { expr, .. } => self.scan_expr(expr, s),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                self.scan_cond(a, s);
                self.scan_cond(b, s);
            }
        }
    }

    fn scan_ir(&self, st: &IrStmt, s: &mut Scan) {
        match st {
            IrStmt::AssignLocal { value, .. }
            | IrStmt::AssignTemp { value, .. }
            | IrStmt::AssignStackReg { value, .. }
            | IrStmt::Expr(value) => self.scan_expr(value, s),
            IrStmt::ArrayStore {
                array,
                index,
                value,
                ..
            } => {
                self.scan_expr(array, s);
                self.scan_expr(index, s);
                self.scan_expr(value, s);
            }
            IrStmt::PutStatic { field, value } => {
                if self.lazy_elsewhere(&field.owner) {
                    s.barrier = true;
                }
                s.written
                    .insert((field.name.clone(), field.descriptor.clone()));
                self.scan_expr(value, s);
            }
            IrStmt::PutField {
                field,
                receiver,
                value,
            } => {
                s.written
                    .insert((field.name.clone(), field.descriptor.clone()));
                self.scan_expr(receiver, s);
                self.scan_expr(value, s);
            }
            IrStmt::MonitorEnter(_) | IrStmt::MonitorExit(_) => s.barrier = true,
        }
    }

    fn scan_stmts(&self, stmts: &[StructuredStmt], s: &mut Scan) {
        for st in stmts {
            // A bulk fill will read its fields just once; keep their original expressions.
            if (self.keep_loop_fields)(st) {
                s.barrier = true;
                continue;
            }
            match st {
                StructuredStmt::Ir(i) => self.scan_ir(i, s),
                StructuredStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    self.scan_cond(cond, s);
                    self.scan_stmts(then_body, s);
                    self.scan_stmts(else_body, s);
                }
                StructuredStmt::While { cond, body } | StructuredStmt::DoWhile { body, cond } => {
                    self.scan_cond(cond, s);
                    self.scan_stmts(body, s);
                }
                StructuredStmt::For {
                    init,
                    cond,
                    step,
                    body,
                } => {
                    if let Some(i) = init {
                        self.scan_ir(i, s);
                    }
                    self.scan_cond(cond, s);
                    if let Some(st) = step {
                        self.scan_ir(st, s);
                    }
                    self.scan_stmts(body, s);
                }
                StructuredStmt::Loop { body } | StructuredStmt::Block(body) => {
                    self.scan_stmts(body, s)
                }
                StructuredStmt::Switch {
                    expr,
                    cases,
                    default,
                } => {
                    self.scan_expr(expr, s);
                    for (_, b) in cases {
                        self.scan_stmts(b, s);
                    }
                    self.scan_stmts(default, s);
                }
                StructuredStmt::TryCatch { try_body, catches } => {
                    self.scan_stmts(try_body, s);
                    for c in catches {
                        self.scan_stmts(&c.body, s);
                    }
                }
                StructuredStmt::Labeled { body, .. } => {
                    self.scan_stmts(std::slice::from_ref(&**body), s)
                }
                StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => self.scan_expr(e, s),
                StructuredStmt::ReturnBool(c) => self.scan_cond(c, s),
                StructuredStmt::Return(None)
                | StructuredStmt::Break
                | StructuredStmt::BreakLabel(_)
                | StructuredStmt::Continue
                | StructuredStmt::ContinueLabel(_) => {}
                StructuredStmt::Dispatch { .. } => s.barrier = true,
            }
        }
    }
}

pub(crate) fn for_each_child_body(
    s: &mut StructuredStmt,
    f: &mut dyn FnMut(&mut Vec<StructuredStmt>),
) {
    match s {
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => {
            f(then_body);
            f(else_body);
        }
        StructuredStmt::While { body, .. }
        | StructuredStmt::For { body, .. }
        | StructuredStmt::DoWhile { body, .. }
        | StructuredStmt::Loop { body }
        | StructuredStmt::Block(body) => f(body),
        StructuredStmt::Switch { cases, default, .. } => {
            for (_, b) in cases.iter_mut() {
                f(b);
            }
            f(default);
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            f(try_body);
            for c in catches.iter_mut() {
                f(&mut c.body);
            }
        }
        StructuredStmt::Labeled { body, .. } => for_each_child_body(body, f),
        _ => {}
    }
}

fn hoisted(e: &IrExpr, map: &BTreeMap<Key, IrExpr>) -> Option<IrExpr> {
    let key = match e {
        IrExpr::GetStatic { field, .. } => (true, &field.owner, &field.name, &field.descriptor),
        IrExpr::GetField {
            field, receiver, ..
        } if matches!(**receiver, IrExpr::This(_)) => {
            (false, &field.owner, &field.name, &field.descriptor)
        }
        _ => return None,
    };
    map.get(&(key.0, key.1.clone(), key.2.clone(), key.3.clone()))
        .cloned()
}

fn replace_expr(e: &mut IrExpr, map: &BTreeMap<Key, IrExpr>) {
    visit_exprs_mut(e, &mut |x| {
        if let Some(t) = hoisted(x, map) {
            *x = t;
        }
    });
}

fn replace_cond(c: &mut IrCondition, map: &BTreeMap<Key, IrExpr>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            replace_expr(lhs, map);
            replace_expr(rhs, map);
        }
        IrCondition::IsNull { expr, .. } => replace_expr(expr, map),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            replace_cond(a, map);
            replace_cond(b, map);
        }
    }
}

fn replace_ir(st: &mut IrStmt, map: &BTreeMap<Key, IrExpr>) {
    for e in lazarus_ir::temps::stmt_exprs_mut(st) {
        replace_expr(e, map);
    }
}

fn replace_in_stmt(s: &mut StructuredStmt, map: &BTreeMap<Key, IrExpr>) {
    match s {
        StructuredStmt::Ir(i) => replace_ir(i, map),
        StructuredStmt::If { cond, .. }
        | StructuredStmt::While { cond, .. }
        | StructuredStmt::DoWhile { cond, .. } => replace_cond(cond, map),
        StructuredStmt::For {
            init, cond, step, ..
        } => {
            if let Some(i) = init {
                replace_ir(i, map);
            }
            replace_cond(cond, map);
            if let Some(st) = step {
                replace_ir(st, map);
            }
        }
        StructuredStmt::Switch { expr, .. } => replace_expr(expr, map),
        StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => replace_expr(e, map),
        StructuredStmt::ReturnBool(c) => replace_cond(c, map),
        StructuredStmt::Labeled { body, .. } => replace_in_stmt(body, map),
        _ => {}
    }
    for_each_child_body(s, &mut |b| {
        for st in b.iter_mut() {
            replace_in_stmt(st, map);
        }
    });
}

pub(crate) fn max_temp(stmts: &[StructuredStmt]) -> Option<u32> {
    let mut max: Option<u32> = None;
    let mut see = |id: u32| max = Some(max.map_or(id, |m: u32| m.max(id)));
    fn expr(e: &IrExpr, see: &mut dyn FnMut(u32)) {
        visit_exprs_pub(e, &mut |x| {
            if let IrExpr::Temp(id, _) = x {
                see(*id);
            }
        });
    }
    fn cond(c: &IrCondition, see: &mut dyn FnMut(u32)) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                expr(lhs, see);
                expr(rhs, see);
            }
            IrCondition::IsNull { expr: e, .. } => expr(e, see),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                cond(a, see);
                cond(b, see);
            }
        }
    }
    fn ir(st: &IrStmt, see: &mut dyn FnMut(u32)) {
        if let IrStmt::AssignTemp { id, .. } = st {
            see(*id);
        }
        let mut st = st.clone();
        for e in lazarus_ir::temps::stmt_exprs_mut(&mut st) {
            expr(e, see);
        }
    }
    fn block(stmts: &[StructuredStmt], see: &mut dyn FnMut(u32)) {
        for s in stmts {
            match s {
                StructuredStmt::Ir(i) => ir(i, see),
                StructuredStmt::If {
                    cond: c,
                    then_body,
                    else_body,
                } => {
                    cond(c, see);
                    block(then_body, see);
                    block(else_body, see);
                }
                StructuredStmt::While { cond: c, body }
                | StructuredStmt::DoWhile { body, cond: c } => {
                    cond(c, see);
                    block(body, see);
                }
                StructuredStmt::For {
                    init,
                    cond: c,
                    step,
                    body,
                } => {
                    if let Some(i) = init {
                        ir(i, see);
                    }
                    cond(c, see);
                    if let Some(st) = step {
                        ir(st, see);
                    }
                    block(body, see);
                }
                StructuredStmt::Loop { body } | StructuredStmt::Block(body) => block(body, see),
                StructuredStmt::Switch {
                    expr: e,
                    cases,
                    default,
                } => {
                    expr(e, see);
                    for (_, b) in cases {
                        block(b, see);
                    }
                    block(default, see);
                }
                StructuredStmt::TryCatch { try_body, catches } => {
                    block(try_body, see);
                    for c in catches {
                        block(&c.body, see);
                    }
                }
                StructuredStmt::Labeled { body, .. } => block(std::slice::from_ref(&**body), see),
                StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => expr(e, see),
                StructuredStmt::ReturnBool(c) => cond(c, see),
                _ => {}
            }
        }
    }
    block(stmts, &mut see);
    max
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::MemberRef;
    use lazarus_ir::{ArrayElemType, CmpOp, IrType, LocalVar, TypeBucket};

    fn local(slot: u16) -> LocalVar {
        LocalVar {
            slot,
            bucket: TypeBucket::Int,
        }
    }
    fn member(owner: &str, name: &str) -> MemberRef {
        MemberRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "[I".into(),
            is_interface: false,
        }
    }
    fn this_field(name: &str) -> IrExpr {
        IrExpr::GetField {
            field: member("M", name),
            receiver: Box::new(IrExpr::This("M".into())),
            ty: IrType::Array(Box::new(ArrayElemType::Int)),
        }
    }
    fn static_of(owner: &str, name: &str) -> IrExpr {
        IrExpr::GetStatic {
            field: member(owner, name),
            ty: IrType::Array(Box::new(ArrayElemType::Int)),
        }
    }
    /// `while (i < 10) { a[i] = b[i]; ...extra }`
    fn copy_loop(a: IrExpr, b: IrExpr, extra: Vec<StructuredStmt>) -> StructuredStmt {
        let i = || IrExpr::Local(local(1), IrType::Int);
        let mut body = vec![StructuredStmt::Ir(IrStmt::ArrayStore {
            elem: ArrayElemType::Int,
            array: a,
            index: i(),
            value: IrExpr::ArrayLoad {
                elem: ArrayElemType::Int,
                array: Box::new(b),
                index: Box::new(i()),
            },
        })];
        body.extend(extra);
        StructuredStmt::While {
            cond: IrCondition::IntCmp {
                op: CmpOp::Lt,
                lhs: i(),
                rhs: IrExpr::IntConst(10),
            },
            body,
        }
    }
    fn call() -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
            kind: lazarus_ir::InvokeKind::Static,
            method: MemberRef {
                owner: "M".into(),
                name: "f".into(),
                descriptor: "()V".into(),
                is_interface: false,
            },
            receiver: None,
            args: vec![],
            ret_ty: IrType::Void,
        }))
    }
    fn hoist(body: &mut Vec<StructuredStmt>, lazy: &[&str]) -> usize {
        let lazy: BTreeSet<String> = lazy.iter().map(|s| s.to_string()).collect();
        hoist_loop_invariant_fields(body, "M", &lazy, false, &|_| false)
    }

    #[test]
    fn reads_in_a_loop_without_calls_are_hoisted() {
        let mut body = vec![copy_loop(this_field("a"), static_of("Other", "b"), vec![])];
        assert_eq!(hoist(&mut body, &[]), 2);
        assert_eq!(body.len(), 3);
        assert!(
            body[..2]
                .iter()
                .all(|s| matches!(s, StructuredStmt::Ir(IrStmt::AssignTemp { .. })))
        );
        let StructuredStmt::While { body: inner, .. } = &body[2] else {
            panic!("loop expected")
        };
        let StructuredStmt::Ir(IrStmt::ArrayStore { array, value, .. }) = &inner[0] else {
            panic!("store expected")
        };
        assert!(matches!(array, IrExpr::Temp(..)));
        assert!(
            matches!(value, IrExpr::ArrayLoad { array, .. } if matches!(**array, IrExpr::Temp(..)))
        );
    }

    #[test]
    fn a_loop_with_a_call_or_a_lazily_initialized_class_keeps_its_reads() {
        let mut with_call = vec![copy_loop(this_field("a"), this_field("b"), vec![call()])];
        assert_eq!(hoist(&mut with_call, &[]), 0);
        let mut lazy = vec![copy_loop(this_field("a"), static_of("Lazy", "b"), vec![])];
        assert_eq!(hoist(&mut lazy, &["Lazy"]), 0);
    }

    #[test]
    fn a_pure_jdk_function_is_no_barrier() {
        let sqrt = StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
            kind: lazarus_ir::InvokeKind::Static,
            method: MemberRef {
                owner: "java/lang/Math".into(),
                name: "sqrt".into(),
                descriptor: "(D)D".into(),
                is_interface: false,
            },
            receiver: None,
            args: vec![IrExpr::DoubleConst(2.0)],
            ret_ty: IrType::Double,
        }));
        let mut body = vec![copy_loop(this_field("a"), this_field("b"), vec![sqrt])];
        assert_eq!(hoist(&mut body, &[]), 2);
        // a call to the client's own static method still is one
        let mut own = vec![copy_loop(this_field("a"), this_field("b"), vec![call()])];
        assert_eq!(hoist(&mut own, &[]), 0);
    }

    #[test]
    fn a_field_the_loop_writes_is_not_hoisted() {
        let write = StructuredStmt::Ir(IrStmt::PutField {
            field: member("M", "a"),
            receiver: IrExpr::This("M".into()),
            value: IrExpr::Null,
        });
        let mut body = vec![copy_loop(this_field("a"), this_field("b"), vec![write])];
        assert_eq!(hoist(&mut body, &[]), 1);
        let StructuredStmt::Ir(IrStmt::AssignTemp { value, .. }) = &body[0] else {
            panic!("hoisted read expected")
        };
        assert!(matches!(value, IrExpr::GetField { field, .. } if field.name == "b"));
    }
}
