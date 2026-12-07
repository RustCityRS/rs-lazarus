//! Bounds-check elimination: array accesses that cannot be out of bounds.
//!
//! Java checks every array access, and the emitted TypeScript does it through the `arrayAt*` /
//! `arrayPut*` helpers. This pass walks a structured method in evaluation order and keeps facts
//! about *pure* expressions (locals, temps, `this`, field reads, `.length`, int constants and int
//! arithmetic over them):
//!
//! - `Ok(a, i)`: `a[i]` was just accessed, so `0 <= i < a.length`
//! - `Lt(i, n)`: `i < n` (`n` may be `a.length`)
//! - `NonNeg(i)`: `i >= 0`
//! - `Len(a, n)`: `a.length == n` (from `a = new T[n]`)
//! - `Same(x, y)`: `x == y` (from `x = y` or `x == y`)
//! - `Initialized(C)`: a preceding static access already ran the first-use check for `C`
//!
//! A fact is dropped as soon as anything it mentions may change: a local, temp or stack register
//! when assigned; a field when any object's field of that name is written; every field after a
//! call, which can write anything (or a class's lazy static initializer, which can too). Facts
//! meet at control-flow joins. A loop keeps the facts nothing inside it can kill, plus what its
//! counter guarantees: `for (i = 0; i < n; i++)` keeps `i >= 0`, and a count-down loop
//! `for (i = a.length - 1; i >= 0; i--)` keeps `i < a.length`.
//!
//! An access is safe when its index is known non-negative and below the array's length; the
//! emitter then writes a plain `a[i]`. A null array still throws a TypeError there, as it does in
//! the helpers. Nodes are identified by address, so anything the emitter rebuilds (a clone) just
//! keeps its checked helper.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::fields::FieldKey;
use lazarus_cfg::StructuredStmt;
use lazarus_classfile::MemberRef;
use lazarus_ir::{
    BinOp, CmpOp, IrCondition, IrExpr, IrStmt, IrType, LocalVar, StackReg, TypeBucket, UnOp,
};

/// Array accesses (`IrExpr::ArrayLoad`, `IrStmt::ArrayStore`) of one structured method that cannot
/// be out of bounds, by the address of their node.
#[derive(Debug, Default)]
pub struct SafeAccesses {
    /// kept apart so a load and a store can never be mistaken for each other
    loads: HashSet<*const IrExpr>,
    stores: HashSet<*const IrStmt>,
    /// locals and temps that are the array of some safe access
    array_locals: HashSet<LocalVar>,
    array_temps: HashSet<u32>,
    /// casts (`IrExpr::CheckCast`) that cannot fail
    casts: HashSet<*const IrExpr>,
}

impl SafeAccesses {
    pub fn load(&self, e: &IrExpr) -> bool {
        self.loads.contains(&(e as *const IrExpr))
    }

    pub fn store(&self, s: &IrStmt) -> bool {
        self.stores.contains(&(s as *const IrStmt))
    }

    /// Whether a cast cannot fail: its value already passed a cast to that class, or an
    /// `instanceof` test for it, and has not changed since.
    pub fn known_cast(&self, e: &IrExpr) -> bool {
        self.casts.contains(&(e as *const IrExpr))
    }

    /// Whether the local is indexed directly (`a[i]`) somewhere. An inferred `const` doing that
    /// can make TypeScript's inference circular (TS7022: `const a = ...; const k = a[i];
    /// b[k] = v;` in a loop), so its declaration needs a type.
    pub fn indexes_local(&self, l: LocalVar) -> bool {
        self.array_locals.contains(&l)
    }

    pub fn indexes_temp(&self, t: u32) -> bool {
        self.array_temps.contains(&t)
    }
}

/// `lazy_classes`: classes whose static initializer runs on first use (any static access of them
/// from another class may run it).
pub fn find_safe_accesses(
    body: &[StructuredStmt],
    this_class: &str,
    lazy_classes: &BTreeSet<String>,
    field_lengths: &HashMap<FieldKey, i32>,
) -> SafeAccesses {
    let mut a = Analyzer {
        env: Env {
            this_class,
            lazy: lazy_classes,
        },
        safe: SafeAccesses::default(),
        field_lengths,
        log: Vec::new(),
    };
    a.block(body, Facts::default());
    a.safe
}

/// The register a catch body receives its exception in.
const EXCEPTION_REG: StackReg = StackReg {
    slot: 0,
    bucket: TypeBucket::Ref,
};

/// Bounds the work per method; dropping facts only loses precision.
const MAX_FACTS: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Key {
    Int(i32),
    This,
    Local(LocalVar),
    Temp(u32),
    Stack(StackReg),
    /// owner, name, descriptor
    Static(Box<(String, String, String)>),
    Field(Box<Key>, Box<(String, String, String)>),
    Len(Box<Key>),
    Bin(BinOp, Box<Key>, Box<Key>),
    Un(UnOp, Box<Key>),
}

/// Something that can change the value of a key.
#[derive(Clone, Debug)]
enum Write {
    Local(LocalVar),
    Temp(u32),
    Stack(StackReg),
    /// a field of this name, on any object
    Field(String),
    Static(String),
    /// arbitrary code: every field and static
    Call,
}

fn field_id(f: &MemberRef) -> Box<(String, String, String)> {
    Box::new((f.owner.clone(), f.name.clone(), f.descriptor.clone()))
}

impl Key {
    /// The size of every non-null array ever assigned to this field.
    fn field_length(&self, lengths: &HashMap<FieldKey, i32>) -> Option<i32> {
        match self {
            Key::Static(f) | Key::Field(_, f) => lengths.get(f.as_ref()).copied(),
            _ => None,
        }
    }

    fn hit_by(&self, w: &Write) -> bool {
        match self {
            Key::Int(_) | Key::This => false,
            Key::Local(l) => matches!(w, Write::Local(x) if x == l),
            Key::Temp(t) => matches!(w, Write::Temp(x) if x == t),
            Key::Stack(s) => matches!(w, Write::Stack(x) if x == s),
            Key::Static(f) => match w {
                Write::Call => true,
                Write::Static(n) => *n == f.1,
                _ => false,
            },
            Key::Field(r, f) => {
                r.hit_by(w)
                    || match w {
                        Write::Call => true,
                        Write::Field(n) => *n == f.1,
                        _ => false,
                    }
            }
            Key::Len(a) | Key::Un(_, a) => a.hit_by(w),
            Key::Bin(_, a, b) => a.hit_by(w) || b.hit_by(w),
        }
    }

    /// The largest value this key can have, from its shape alone.
    fn max_value(&self) -> Option<i64> {
        match self {
            Key::Int(c) => Some(*c as i64),
            Key::Bin(BinOp::IAnd, a, b) => match (&**a, &**b) {
                (_, Key::Int(m)) | (Key::Int(m), _) if *m >= 0 => Some(*m as i64),
                _ => None,
            },
            Key::Bin(BinOp::IUShr, _, b) => match &**b {
                Key::Int(s) if s & 31 != 0 => Some(0xffff_ffff_i64 >> (s & 31)),
                _ => None,
            },
            Key::Un(UnOp::I2C, _) => Some(0xffff),
            Key::Un(UnOp::I2B, _) => Some(0x7f),
            Key::Un(UnOp::I2S, _) => Some(0x7fff),
            _ => None,
        }
    }
}

fn key_of(e: &IrExpr) -> Option<Key> {
    Some(match e {
        IrExpr::IntConst(c) => Key::Int(*c),
        IrExpr::This(_) => Key::This,
        IrExpr::Local(l, _) => Key::Local(*l),
        IrExpr::Temp(t, _) => Key::Temp(*t),
        IrExpr::StackReg(r, _) => Key::Stack(*r),
        IrExpr::GetStatic { field, .. } => Key::Static(field_id(field)),
        IrExpr::GetField {
            field, receiver, ..
        } => Key::Field(Box::new(key_of(receiver)?), field_id(field)),
        IrExpr::ArrayLength(a) => Key::Len(Box::new(key_of(a)?)),
        IrExpr::BinOp {
            op:
                op @ (BinOp::IAdd
                | BinOp::ISub
                | BinOp::IMul
                | BinOp::IAnd
                | BinOp::IOr
                | BinOp::IXor
                | BinOp::IShl
                | BinOp::IShr
                | BinOp::IUShr),
            lhs,
            rhs,
            ..
        } => Key::Bin(*op, Box::new(key_of(lhs)?), Box::new(key_of(rhs)?)),
        IrExpr::UnOp {
            op: op @ (UnOp::INeg | UnOp::I2B | UnOp::I2C | UnOp::I2S),
            operand,
            ..
        } => Key::Un(*op, Box::new(key_of(operand)?)),
        // a cast does not change the value (it may only throw)
        IrExpr::CheckCast { expr, .. } => return key_of(expr),
        _ => return None,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Fact {
    Initialized(String),
    Ok(Key, Key),
    Lt(Key, Key),
    NonNeg(Key),
    Len(Key, Key),
    Same(Key, Key),
    /// the value is null or an instance of the class
    Is(Key, String),
}

impl Fact {
    fn hit_by(&self, w: &Write) -> bool {
        match self {
            Fact::Initialized(_) => false,
            Fact::NonNeg(a) | Fact::Is(a, _) => a.hit_by(w),
            Fact::Ok(a, b) | Fact::Lt(a, b) | Fact::Len(a, b) | Fact::Same(a, b) => {
                a.hit_by(w) || b.hit_by(w)
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Facts(BTreeSet<Fact>);

fn meet(a: Facts, b: Facts) -> Facts {
    Facts(a.0.intersection(&b.0).cloned().collect())
}

/// Facts after a join where either side may not be reached (`None`: that path never gets there).
fn meet_opt(a: Option<Facts>, b: Option<Facts>) -> Option<Facts> {
    match (a, b) {
        (Some(a), Some(b)) => Some(meet(a, b)),
        (a, None) => a,
        (None, b) => b,
    }
}

impl Facts {
    fn add(&mut self, f: Fact) {
        if self.0.len() < MAX_FACTS {
            self.0.insert(f);
        }
    }

    fn kill(&mut self, w: &Write) {
        self.0.retain(|f| !f.hit_by(w));
    }

    fn without(&self, ws: &Writes) -> Facts {
        if ws.everything {
            return Facts::default();
        }
        Facts(
            self.0
                .iter()
                .filter(|f| !ws.list.iter().any(|w| f.hit_by(w)))
                .cloned()
                .collect(),
        )
    }

    /// `k` and the keys known equal to it.
    fn class(&self, k: &Key) -> Vec<Key> {
        let mut out = vec![k.clone()];
        for f in &self.0 {
            if let Fact::Same(x, y) = f {
                if x == k {
                    out.push(y.clone());
                } else if y == k {
                    out.push(x.clone());
                }
            }
        }
        out
    }

    fn nonneg(&self, k: &Key, depth: u8) -> bool {
        depth <= 6 && self.class(k).iter().any(|k| self.nonneg_one(k, depth + 1))
    }

    fn nonneg_one(&self, k: &Key, d: u8) -> bool {
        let by_shape = match k {
            Key::Int(c) => *c >= 0,
            Key::Len(_) | Key::Un(UnOp::I2C, _) => true,
            // `x & y` clears the sign bit when either side has it clear
            Key::Bin(BinOp::IAnd, a, b) => self.nonneg(a, d) || self.nonneg(b, d),
            Key::Bin(BinOp::IOr | BinOp::IXor, a, b) => self.nonneg(a, d) && self.nonneg(b, d),
            Key::Bin(BinOp::IUShr, _, b) => matches!(**b, Key::Int(s) if s & 31 != 0),
            Key::Bin(BinOp::IShr, a, _) => self.nonneg(a, d),
            _ => false,
        };
        by_shape
            || self.0.iter().any(|f| match f {
                Fact::NonNeg(x) | Fact::Ok(_, x) => x == k,
                _ => false,
            })
    }

    /// `i < n` for an int value `n`
    fn lt_value(&self, i: &Key, n: &Key) -> bool {
        for n in self.class(n) {
            for i in self.class(i) {
                if self.0.contains(&Fact::Lt(i.clone(), n.clone())) {
                    return true;
                }
                if let Key::Int(m) = n {
                    if i.max_value().is_some_and(|c| c < m as i64) {
                        return true;
                    }
                    let below_const = self
                        .0
                        .iter()
                        .any(|f| matches!(f, Fact::Lt(x, Key::Int(c)) if *x == i && *c <= m));
                    if below_const {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// `i < a.length`
    fn below(&self, i: &Key, a: &Key, field_lengths: &HashMap<FieldKey, i32>) -> bool {
        for a in self.class(a) {
            if let Some(n) = a.field_length(field_lengths)
                && self.lt_value(i, &Key::Int(n))
            {
                return true;
            }
            let len = Key::Len(Box::new(a.clone()));
            for i2 in self.class(i) {
                if self.0.contains(&Fact::Ok(a.clone(), i2.clone()))
                    || self.0.contains(&Fact::Lt(i2.clone(), len.clone()))
                {
                    return true;
                }
            }
            let lengths: Vec<Key> = self
                .0
                .iter()
                .filter_map(|f| match f {
                    Fact::Len(x, n) if *x == a => Some(n.clone()),
                    _ => None,
                })
                .collect();
            if lengths.iter().any(|n| self.lt_value(i, n)) {
                return true;
            }
        }
        false
    }
}

/// What a comparison that held tells about its operands.
fn imply(op: CmpOp, l: Option<&Key>, r: Option<&Key>, f: &mut Facts) {
    let (Some(l), Some(r)) = (l, r) else {
        return;
    };
    // x < y
    let lt = |f: &mut Facts, x: &Key, y: &Key| {
        f.add(Fact::Lt(x.clone(), y.clone()));
        if matches!(x, Key::Int(c) if *c >= -1) {
            f.add(Fact::NonNeg(y.clone()));
        }
    };
    // x <= y
    let le = |f: &mut Facts, x: &Key, y: &Key| {
        if let Key::Int(c) = y
            && *c < i32::MAX
        {
            f.add(Fact::Lt(x.clone(), Key::Int(c + 1)));
        }
        if matches!(x, Key::Int(c) if *c >= 0) {
            f.add(Fact::NonNeg(y.clone()));
        }
    };
    match op {
        CmpOp::Lt => lt(f, l, r),
        CmpOp::Gt => lt(f, r, l),
        CmpOp::Le => le(f, l, r),
        CmpOp::Ge => le(f, r, l),
        CmpOp::Eq if l != r => f.add(Fact::Same(l.clone(), r.clone())),
        CmpOp::Eq | CmpOp::Ne => {}
    }
}

#[derive(Clone, Copy)]
struct Env<'a> {
    this_class: &'a str,
    lazy: &'a BTreeSet<String>,
}

impl Env<'_> {
    /// Whether touching a static of `owner` may run its initializer first.
    fn runs_init(&self, owner: &str) -> bool {
        owner != self.this_class && self.lazy.contains(owner)
    }
}

/// Everything a piece of code may write.
#[derive(Default)]
struct Writes {
    list: Vec<Write>,
    /// code this pass does not follow (a dispatch loop): assume it writes everything
    everything: bool,
}

impl Writes {
    fn of_block(env: Env, b: &[StructuredStmt]) -> Self {
        let mut w = Writes::default();
        walk_block(b, 0, &mut |n, _| w.node(env, n));
        w
    }

    fn node(&mut self, env: Env, n: Node) {
        match n {
            Node::Stmt(s) => match s {
                IrStmt::AssignLocal { dst, .. } => self.list.push(Write::Local(*dst)),
                IrStmt::AssignTemp { id, .. } => self.list.push(Write::Temp(*id)),
                IrStmt::AssignStackReg { reg, .. } => self.list.push(Write::Stack(*reg)),
                IrStmt::PutField { field, .. } => self.list.push(Write::Field(field.name.clone())),
                IrStmt::PutStatic { field, .. } => {
                    if env.runs_init(&field.owner) {
                        self.list.push(Write::Call);
                    }
                    self.list.push(Write::Static(field.name.clone()));
                }
                IrStmt::MonitorEnter(_) | IrStmt::MonitorExit(_) => self.list.push(Write::Call),
                IrStmt::ArrayStore { .. } | IrStmt::Expr(_) => {}
            },
            Node::Expr(e) => match e {
                e if crate::hoist::is_pure_jdk_call(e) => {}
                IrExpr::Invoke { .. }
                | IrExpr::NewObject { .. }
                | IrExpr::NewExternal { .. }
                | IrExpr::StringConcat(_) => self.list.push(Write::Call),
                IrExpr::GetStatic { field, .. } if env.runs_init(&field.owner) => {
                    self.list.push(Write::Call)
                }
                IrExpr::Alloc(owner) if env.runs_init(owner) => self.list.push(Write::Call),
                IrExpr::PostIncLocal { var, .. } => self.list.push(Write::Local(*var)),
                IrExpr::PostIncField { field, .. } => {
                    self.list.push(Write::Field(field.name.clone()))
                }
                IrExpr::PostIncStatic { field, .. } => {
                    if env.runs_init(&field.owner) {
                        self.list.push(Write::Call);
                    }
                    self.list.push(Write::Static(field.name.clone()));
                }
                _ => {}
            },
            Node::CatchEntry => self.list.push(Write::Stack(EXCEPTION_REG)),
            Node::Opaque => self.everything = true,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Node<'a> {
    Stmt(&'a IrStmt),
    Expr(&'a IrExpr),
    /// a catch body starts: the exception register is written
    CatchEntry,
    /// code that is not walked
    Opaque,
}

/// Visits every statement and expression, with the number of loops it is nested in.
pub(crate) fn walk_block<'a>(
    b: &'a [StructuredStmt],
    depth: u32,
    cb: &mut impl FnMut(Node<'a>, u32),
) {
    for s in b {
        walk_structured(s, depth, cb);
    }
}

fn walk_structured<'a>(s: &'a StructuredStmt, depth: u32, cb: &mut impl FnMut(Node<'a>, u32)) {
    match s {
        StructuredStmt::Ir(st) => walk_stmt(st, depth, cb),
        StructuredStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            walk_cond(cond, depth, cb);
            walk_block(then_body, depth, cb);
            walk_block(else_body, depth, cb);
        }
        StructuredStmt::While { cond, body } | StructuredStmt::DoWhile { body, cond } => {
            walk_cond(cond, depth + 1, cb);
            walk_block(body, depth + 1, cb);
        }
        StructuredStmt::For {
            init,
            cond,
            step,
            body,
        } => {
            if let Some(i) = init {
                walk_stmt(i, depth, cb);
            }
            walk_cond(cond, depth + 1, cb);
            if let Some(s) = step {
                walk_stmt(s, depth + 1, cb);
            }
            walk_block(body, depth + 1, cb);
        }
        StructuredStmt::Loop { body } => walk_block(body, depth + 1, cb),
        StructuredStmt::Block(body) => walk_block(body, depth, cb),
        StructuredStmt::Switch {
            expr,
            cases,
            default,
        } => {
            walk_expr(expr, depth, cb);
            for (_, b) in cases {
                walk_block(b, depth, cb);
            }
            walk_block(default, depth, cb);
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            walk_block(try_body, depth, cb);
            for c in catches {
                cb(Node::CatchEntry, depth);
                walk_block(&c.body, depth, cb);
            }
        }
        StructuredStmt::Labeled { body, .. } => walk_structured(body, depth, cb),
        StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => walk_expr(e, depth, cb),
        StructuredStmt::ReturnBool(c) => walk_cond(c, depth, cb),
        StructuredStmt::Return(None)
        | StructuredStmt::Break
        | StructuredStmt::BreakLabel(_)
        | StructuredStmt::Continue
        | StructuredStmt::ContinueLabel(_) => {}
        StructuredStmt::Dispatch { .. } => cb(Node::Opaque, depth),
    }
}

fn walk_stmt<'a>(s: &'a IrStmt, depth: u32, cb: &mut impl FnMut(Node<'a>, u32)) {
    cb(Node::Stmt(s), depth);
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. } => walk_expr(value, depth, cb),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            walk_expr(array, depth, cb);
            walk_expr(index, depth, cb);
            walk_expr(value, depth, cb);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            walk_expr(receiver, depth, cb);
            walk_expr(value, depth, cb);
        }
        IrStmt::Expr(e) | IrStmt::MonitorEnter(e) | IrStmt::MonitorExit(e) => {
            walk_expr(e, depth, cb)
        }
    }
}

fn walk_cond<'a>(c: &'a IrCondition, depth: u32, cb: &mut impl FnMut(Node<'a>, u32)) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            walk_expr(lhs, depth, cb);
            walk_expr(rhs, depth, cb);
        }
        IrCondition::IsNull { expr, .. } => walk_expr(expr, depth, cb),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            walk_cond(a, depth, cb);
            walk_cond(b, depth, cb);
        }
    }
}

fn walk_expr<'a>(e: &'a IrExpr, depth: u32, cb: &mut impl FnMut(Node<'a>, u32)) {
    cb(Node::Expr(e), depth);
    match e {
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            walk_expr(lhs, depth, cb);
            walk_expr(rhs, depth, cb);
        }
        IrExpr::UnOp { operand: x, .. }
        | IrExpr::ArrayLength(x)
        | IrExpr::GetField { receiver: x, .. }
        | IrExpr::NewArray { length: x, .. }
        | IrExpr::CheckCast { expr: x, .. }
        | IrExpr::InstanceOf { expr: x, .. }
        | IrExpr::PostIncField { receiver: x, .. } => walk_expr(x, depth, cb),
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                walk_expr(r, depth, cb);
            }
            for a in args {
                walk_expr(a, depth, cb);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                walk_expr(a, depth, cb);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            walk_cond(cond, depth, cb);
            walk_expr(then_expr, depth, cb);
            walk_expr(else_expr, depth, cb);
        }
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
        | IrExpr::GetStatic { .. }
        | IrExpr::Alloc(_)
        | IrExpr::PostIncStatic { .. }
        | IrExpr::PostIncLocal { .. } => {}
    }
}

/// An unlabeled `break` that leaves this loop (not one inside a nested loop or switch).
fn breaks_out(b: &[StructuredStmt]) -> bool {
    b.iter().any(|s| match s {
        StructuredStmt::Break => true,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => breaks_out(then_body) || breaks_out(else_body),
        StructuredStmt::TryCatch { try_body, catches } => {
            breaks_out(try_body) || catches.iter().any(|c| breaks_out(&c.body))
        }
        StructuredStmt::Labeled { body, .. } => breaks_out(std::slice::from_ref(body.as_ref())),
        StructuredStmt::Block(body) => breaks_out(body),
        _ => false,
    })
}

/// Any `continue L`, at any depth. For a `do`-`while` labeled `L` it goes to the condition; one
/// that targets an outer loop is counted too, which only loses precision.
fn continues_labeled(b: &[StructuredStmt]) -> bool {
    b.iter().any(|s| match s {
        StructuredStmt::ContinueLabel(_) => true,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => continues_labeled(then_body) || continues_labeled(else_body),
        StructuredStmt::While { body, .. }
        | StructuredStmt::For { body, .. }
        | StructuredStmt::DoWhile { body, .. }
        | StructuredStmt::Loop { body }
        | StructuredStmt::Block(body) => continues_labeled(body),
        StructuredStmt::Switch { cases, default, .. } => {
            cases.iter().any(|(_, b)| continues_labeled(b)) || continues_labeled(default)
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            continues_labeled(try_body) || catches.iter().any(|c| continues_labeled(&c.body))
        }
        StructuredStmt::Labeled { body, .. } => {
            continues_labeled(std::slice::from_ref(body.as_ref()))
        }
        _ => false,
    })
}

/// An unlabeled `continue` of this loop (`continue` inside a switch continues the loop too).
fn continues(b: &[StructuredStmt]) -> bool {
    b.iter().any(|s| match s {
        StructuredStmt::Continue => true,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => continues(then_body) || continues(else_body),
        StructuredStmt::TryCatch { try_body, catches } => {
            continues(try_body) || catches.iter().any(|c| continues(&c.body))
        }
        StructuredStmt::Switch { cases, default, .. } => {
            cases.iter().any(|(_, b)| continues(b)) || continues(default)
        }
        StructuredStmt::Labeled { body, .. } => continues(std::slice::from_ref(body.as_ref())),
        StructuredStmt::Block(body) => continues(body),
        _ => false,
    })
}

fn breaks_to(s: &StructuredStmt, label: u32) -> bool {
    let look = |b: &[StructuredStmt]| b.iter().any(|s| breaks_to(s, label));
    match s {
        StructuredStmt::BreakLabel(l) => *l == label,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => look(then_body) || look(else_body),
        StructuredStmt::While { body, .. }
        | StructuredStmt::For { body, .. }
        | StructuredStmt::DoWhile { body, .. }
        | StructuredStmt::Loop { body }
        | StructuredStmt::Block(body) => look(body),
        StructuredStmt::Switch { cases, default, .. } => {
            cases.iter().any(|(_, b)| look(b)) || look(default)
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            look(try_body) || catches.iter().any(|c| look(&c.body))
        }
        StructuredStmt::Labeled { body, .. } => breaks_to(body, label),
        _ => false,
    }
}

/// The conditions that all hold whenever `c` is true.
fn conjuncts<'a>(c: &'a IrCondition, out: &mut Vec<&'a IrCondition>) {
    match c {
        IrCondition::And(a, b) => {
            conjuncts(a, out);
            conjuncts(b, out);
        }
        other => out.push(other),
    }
}

/// How a loop changes the local `l`: `Some(d)` when the loop body (and step) writes it exactly once,
/// as `l += d`, outside any nested loop (so at most once per iteration), and not in the condition.
fn single_step(
    l: LocalVar,
    cond: &IrCondition,
    body: &[StructuredStmt],
    step: Option<&IrStmt>,
) -> Option<i32> {
    let mut in_cond = false;
    walk_cond(cond, 0, &mut |n, _| {
        if writes_local(n, l) {
            in_cond = true;
        }
    });
    if in_cond {
        return None;
    }
    let mut writes: Vec<(Option<i32>, u32)> = Vec::new();
    let mut see = |n: Node, depth: u32| {
        if writes_local(n, l) {
            writes.push((step_delta(n, l), depth));
        }
    };
    walk_block(body, 0, &mut see);
    if let Some(s) = step {
        walk_stmt(s, 0, &mut see);
    }
    match writes.as_slice() {
        [(Some(d), 0)] => Some(*d),
        _ => None,
    }
}

fn writes_local(n: Node, l: LocalVar) -> bool {
    match n {
        Node::Stmt(IrStmt::AssignLocal { dst, .. }) => *dst == l,
        Node::Expr(IrExpr::PostIncLocal { var, .. }) => *var == l,
        _ => false,
    }
}

fn step_delta(n: Node, l: LocalVar) -> Option<i32> {
    let is_l = |e: &IrExpr| matches!(e, IrExpr::Local(x, _) if *x == l);
    match n {
        Node::Expr(IrExpr::PostIncLocal { delta, .. }) => Some(*delta),
        Node::Stmt(IrStmt::AssignLocal {
            value: IrExpr::BinOp { op, lhs, rhs, .. },
            ..
        }) => match (op, &**lhs, &**rhs) {
            (BinOp::IAdd, x, IrExpr::IntConst(d)) | (BinOp::IAdd, IrExpr::IntConst(d), x)
                if is_l(x) =>
            {
                Some(*d)
            }
            (BinOp::ISub, x, IrExpr::IntConst(d)) if is_l(x) && *d != i32::MIN => Some(-*d),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a field holds exactly the int stored into it. A `boolean` field is stored as
/// `v !== 0` and read back as 0 or 1, so it says nothing about `v`.
fn stores_as_is(field: &MemberRef) -> bool {
    field.descriptor != "Z"
}

#[derive(Clone, Copy)]
enum Site<'a> {
    Load(&'a IrExpr),
    Store(&'a IrStmt),
}

/// What an assigned value tells about the variable it goes into.
struct ValueInfo {
    key: Option<Key>,
    nonneg: bool,
    /// keys the value is below
    below: Vec<Key>,
    /// the length, when the value is a new array
    len: Option<Key>,
}

struct Analyzer<'a> {
    env: Env<'a>,
    safe: SafeAccesses,
    field_lengths: &'a HashMap<FieldKey, i32>,
    /// every write so far, in evaluation order
    log: Vec<Write>,
}

impl Analyzer<'_> {
    // Only seed from a read the emitted statement must perform. An expression nested
    // in an argument, for example, may disappear when a dummy argument is dropped.
    fn learn_static_read(&self, e: &IrExpr, f: &mut Facts) {
        if let IrExpr::GetStatic { field, .. } = e
            && self.env.runs_init(&field.owner)
        {
            f.add(Fact::Initialized(field.owner.clone()));
        }
    }

    fn first_use(&mut self, owner: &str, f: &mut Facts) {
        if self.env.runs_init(owner) && !f.0.contains(&Fact::Initialized(owner.to_owned())) {
            self.kill(Write::Call, f);
        }
    }

    fn kill(&mut self, w: Write, f: &mut Facts) {
        f.kill(&w);
        self.log.push(w);
    }

    fn killed_since(&self, mark: usize, k: &Key) -> bool {
        self.log[mark..].iter().any(|w| k.hit_by(w))
    }

    /// Records the access `array[index]` at `site`. `a_mark` / `i_mark`: the log position right
    /// before the array / the index was evaluated. A key written after that may no longer name the
    /// value the access uses (a lazy `$clinit()` inside the expression itself can change a field
    /// it read earlier).
    fn access(
        &mut self,
        site: Site,
        array: &IrExpr,
        a_mark: usize,
        index: &IrExpr,
        i_mark: usize,
        f: &mut Facts,
    ) {
        let (Some(a), Some(i)) = (key_of(array), key_of(index)) else {
            return;
        };
        if self.killed_since(a_mark, &a) || self.killed_since(i_mark, &i) {
            return;
        }
        if f.nonneg(&i, 0) && f.below(&i, &a, self.field_lengths) {
            match site {
                Site::Load(e) => self.safe.loads.insert(e as *const IrExpr),
                Site::Store(s) => self.safe.stores.insert(s as *const IrStmt),
            };
            let mut base = array;
            while let IrExpr::CheckCast { expr, .. } = base {
                base = expr;
            }
            match base {
                IrExpr::Local(l, _) => {
                    self.safe.array_locals.insert(*l);
                }
                IrExpr::Temp(t, _) => {
                    self.safe.array_temps.insert(*t);
                }
                _ => {}
            }
        }
        f.add(Fact::Ok(a, i));
    }

    fn expr(&mut self, e: &IrExpr, f: &mut Facts) {
        match e {
            IrExpr::ArrayLoad { array, index, .. } => {
                let a_mark = self.log.len();
                self.expr(array, f);
                let i_mark = self.log.len();
                self.expr(index, f);
                self.access(Site::Load(e), array, a_mark, index, i_mark, f);
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                self.expr(lhs, f);
                self.expr(rhs, f);
            }
            IrExpr::CheckCast { expr: x, target } => {
                let mark = self.log.len();
                self.expr(x, f);
                if let (IrType::Ref(class), Some(k)) = (target, key_of(x))
                    && !self.killed_since(mark, &k)
                {
                    let fact = Fact::Is(k, class.clone());
                    if f.0.contains(&fact) {
                        self.safe.casts.insert(e as *const IrExpr);
                    } else {
                        f.add(fact);
                    }
                }
            }
            IrExpr::UnOp { operand: x, .. }
            | IrExpr::ArrayLength(x)
            | IrExpr::GetField { receiver: x, .. }
            | IrExpr::NewArray { length: x, .. }
            | IrExpr::InstanceOf { expr: x, .. } => self.expr(x, f),
            IrExpr::GetStatic { field, .. } => self.first_use(&field.owner, f),
            IrExpr::Invoke { receiver, args, .. } => {
                if let Some(r) = receiver {
                    self.expr(r, f);
                }
                for a in args {
                    self.expr(a, f);
                }
                // a pure JDK function changes nothing that is known
                if !crate::hoist::is_pure_jdk_call(e) {
                    self.kill(Write::Call, f);
                }
            }
            IrExpr::NewObject { class, args, .. } => {
                // The new instruction runs before the constructor argument expressions.
                self.first_use(class, f);
                for a in args {
                    self.expr(a, f);
                }
                self.kill(Write::Call, f);
            }
            IrExpr::NewExternal { args, .. } | IrExpr::StringConcat(args) => {
                for a in args {
                    self.expr(a, f);
                }
                self.kill(Write::Call, f);
            }
            IrExpr::ArrayInit { elements: xs, .. } | IrExpr::MultiANewArray { dims: xs, .. } => {
                for x in xs {
                    self.expr(x, f);
                }
            }
            IrExpr::PostIncField {
                receiver, field, ..
            } => {
                self.expr(receiver, f);
                self.kill(Write::Field(field.name.clone()), f);
            }
            IrExpr::PostIncStatic { field, .. } => {
                self.first_use(&field.owner, f);
                self.kill(Write::Static(field.name.clone()), f);
            }
            IrExpr::PostIncLocal { var, .. } => self.kill(Write::Local(*var), f),
            IrExpr::Alloc(class) => self.first_use(class, f),
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                let (mut t, mut e) = self.cond(cond, std::mem::take(f));
                self.expr(then_expr, &mut t);
                self.expr(else_expr, &mut e);
                *f = meet(t, e);
            }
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
            | IrExpr::StackReg(..) => {}
        }
    }

    /// The facts when `c` is true and when it is false.
    fn cond(&mut self, c: &IrCondition, mut f: Facts) -> (Facts, Facts) {
        match c {
            IrCondition::IntCmp { op, lhs, rhs } => {
                let start = self.log.len();
                self.expr(lhs, &mut f);
                let mark = self.log.len();
                self.expr(rhs, &mut f);
                let l = key_of(lhs).filter(|k| !self.killed_since(start, k));
                let r = key_of(rhs).filter(|k| !self.killed_since(mark, k));
                let mut t = f.clone();
                imply(*op, l.as_ref(), r.as_ref(), &mut t);
                imply(op.invert(), l.as_ref(), r.as_ref(), &mut f);
                // `x instanceof C` compared with 0
                let test = match (lhs, rhs) {
                    (IrExpr::InstanceOf { expr, target }, IrExpr::IntConst(0))
                    | (IrExpr::IntConst(0), IrExpr::InstanceOf { expr, target }) => {
                        Some((expr, target))
                    }
                    _ => None,
                };
                if let Some((x, IrType::Ref(class))) = test
                    && let Some(k) = key_of(x).filter(|k| !self.killed_since(start, k))
                {
                    match op {
                        CmpOp::Ne => t.add(Fact::Is(k, class.clone())),
                        CmpOp::Eq => f.add(Fact::Is(k, class.clone())),
                        _ => {}
                    }
                }
                (t, f)
            }
            IrCondition::RefCmp { lhs, rhs, .. } => {
                self.expr(lhs, &mut f);
                self.expr(rhs, &mut f);
                (f.clone(), f)
            }
            IrCondition::IsNull { expr, .. } => {
                self.expr(expr, &mut f);
                (f.clone(), f)
            }
            IrCondition::And(a, b) => {
                let (ta, fa) = self.cond(a, f);
                let (tb, fb) = self.cond(b, ta);
                (tb, meet(fa, fb))
            }
            IrCondition::Or(a, b) => {
                let (ta, fa) = self.cond(a, f);
                let (tb, fb) = self.cond(b, fa);
                (meet(ta, tb), fb)
            }
        }
    }

    fn value_info(&self, value: &IrExpr, f: &Facts) -> ValueInfo {
        let key = key_of(value);
        let nonneg = key.as_ref().is_some_and(|k| f.nonneg(k, 0));
        let mut below = Vec::new();
        // `x - c` with `c >= 1` and `x >= 0` is below `x` (and cannot wrap)
        if let Some(Key::Bin(op, x, c)) = &key {
            let c = match (op, &**c) {
                (BinOp::ISub, Key::Int(c)) => Some(*c as i64),
                (BinOp::IAdd, Key::Int(c)) => Some(-(*c as i64)),
                _ => None,
            };
            if c.is_some_and(|c| c >= 1) && f.nonneg(x, 0) {
                below.push((**x).clone());
            }
        }
        let len = match value {
            IrExpr::NewArray { length, .. } => key_of(length),
            IrExpr::ArrayInit { elements, .. } => i32::try_from(elements.len()).ok().map(Key::Int),
            IrExpr::MultiANewArray { dims, .. } => dims.first().and_then(key_of),
            _ => key
                .as_ref()
                .and_then(|k| k.field_length(self.field_lengths))
                .map(Key::Int),
        };
        ValueInfo {
            key,
            nonneg,
            below,
            len,
        }
    }

    /// After `target = value` (with `w` the write to `target`, already applied).
    fn learn(&mut self, target: Key, w: &Write, info: ValueInfo, f: &mut Facts) {
        if info.nonneg {
            f.add(Fact::NonNeg(target.clone()));
        }
        for x in info.below {
            if !x.hit_by(w) {
                f.add(Fact::Lt(target.clone(), x));
            }
        }
        if let Some(n) = info.len
            && !n.hit_by(w)
        {
            f.add(Fact::Len(target.clone(), n));
        }
        if let Some(k) = info.key
            && !k.hit_by(w)
            && k != target
        {
            f.add(Fact::Same(target, k));
        }
    }

    /// `value_info` of a value whose evaluation started at log position `start`, without the keys
    /// something run during it (a lazy `$clinit()`) may have changed after they were read.
    fn fresh_value_info(&self, start: usize, value: &IrExpr, f: &Facts) -> ValueInfo {
        let mut info = self.value_info(value, f);
        if info
            .key
            .as_ref()
            .is_some_and(|k| self.killed_since(start, k))
        {
            info.key = None;
            info.below.clear();
        }
        if info
            .len
            .as_ref()
            .is_some_and(|k| self.killed_since(start, k))
        {
            info.len = None;
        }
        info
    }

    fn assign(&mut self, target: Key, w: Write, value: &IrExpr, f: &mut Facts) {
        let start = self.log.len();
        self.expr(value, f);
        self.learn_static_read(value, f);
        let info = self.fresh_value_info(start, value, f);
        self.kill(w.clone(), f);
        self.learn(target, &w, info, f);
    }

    fn stmt(&mut self, s: &IrStmt, f: &mut Facts) {
        match s {
            IrStmt::AssignLocal { dst, value } => {
                self.assign(Key::Local(*dst), Write::Local(*dst), value, f)
            }
            IrStmt::AssignTemp { id, value, .. } => {
                self.assign(Key::Temp(*id), Write::Temp(*id), value, f)
            }
            IrStmt::AssignStackReg { reg, value, .. } => {
                self.assign(Key::Stack(*reg), Write::Stack(*reg), value, f)
            }
            IrStmt::ArrayStore {
                array,
                index,
                value,
                ..
            } => {
                let a_mark = self.log.len();
                self.expr(array, f);
                // The store must evaluate its array before its index and value.
                self.learn_static_read(array, f);
                let i_mark = self.log.len();
                self.expr(index, f);
                self.expr(value, f);
                self.access(Site::Store(s), array, a_mark, index, i_mark, f);
            }
            IrStmt::PutField {
                field,
                receiver,
                value,
            } => {
                let r_mark = self.log.len();
                self.expr(receiver, f);
                let v_mark = self.log.len();
                self.expr(value, f);
                let w = Write::Field(field.name.clone());
                let target = key_of(receiver)
                    .filter(|r| !self.killed_since(r_mark, r) && !r.hit_by(&w))
                    .map(|r| Key::Field(Box::new(r), field_id(field)));
                let info = self.fresh_value_info(v_mark, value, f);
                self.kill(w.clone(), f);
                if let Some(t) = target
                    && stores_as_is(field)
                {
                    self.learn(t, &w, info, f);
                }
            }
            IrStmt::PutStatic { field, value } => {
                let start = self.log.len();
                self.expr(value, f);
                self.learn_static_read(value, f);
                // putstatic receives an already evaluated value. Initialization can now
                // replace a field that supplied that value, invalidating the alias.
                self.first_use(&field.owner, f);
                if self.env.runs_init(&field.owner) {
                    f.add(Fact::Initialized(field.owner.clone()));
                }
                let w = Write::Static(field.name.clone());
                let info = self.fresh_value_info(start, value, f);
                self.kill(w.clone(), f);
                if stores_as_is(field) {
                    self.learn(Key::Static(field_id(field)), &w, info, f);
                }
            }
            IrStmt::Expr(e) => self.expr(e, f),
            IrStmt::MonitorEnter(e) | IrStmt::MonitorExit(e) => {
                self.expr(e, f);
                self.kill(Write::Call, f);
            }
        }
    }

    /// `None` when control never comes out of the end.
    fn block(&mut self, b: &[StructuredStmt], f: Facts) -> Option<Facts> {
        let mut cur = Some(f);
        for s in b {
            // after a statement that never completes, nothing is known
            let input = cur.take().unwrap_or_default();
            cur = self.structured(s, input);
        }
        cur
    }

    fn structured(&mut self, s: &StructuredStmt, mut f: Facts) -> Option<Facts> {
        let env = self.env;
        match s {
            StructuredStmt::Ir(st) => {
                self.stmt(st, &mut f);
                Some(f)
            }
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let (t, e) = self.cond(cond, f);
                let a = self.block(then_body, t);
                let b = self.block(else_body, e);
                meet_opt(a, b)
            }
            StructuredStmt::While { cond, body } => self.top_tested_loop(cond, body, None, f),
            StructuredStmt::For {
                init,
                cond,
                step,
                body,
            } => {
                if let Some(i) = init {
                    self.stmt(i, &mut f);
                }
                self.top_tested_loop(cond, body, step.as_deref(), f)
            }
            StructuredStmt::DoWhile { body, cond } => {
                let mut ws = Writes::of_block(env, body);
                walk_cond(cond, 0, &mut |n, _| ws.node(env, n));
                let h = f.without(&ws);
                let end = self.block(body, h.clone());
                let at_cond = if continues(body) || continues_labeled(body) {
                    meet_opt(end, Some(h.clone()))
                } else {
                    end
                };
                let exit = at_cond.map(|c| self.cond(cond, c).1);
                if breaks_out(body) {
                    meet_opt(exit, Some(h))
                } else {
                    exit
                }
            }
            StructuredStmt::Loop { body } => {
                let h = f.without(&Writes::of_block(env, body));
                self.block(body, h.clone());
                breaks_out(body).then_some(h)
            }
            StructuredStmt::Switch {
                expr,
                cases,
                default,
            } => {
                self.expr(expr, &mut f);
                let mut ws = Writes::of_block(env, default);
                for (_, b) in cases {
                    walk_block(b, 0, &mut |n, _| ws.node(env, n));
                }
                // a case can also be entered by falling through from the one before it
                let h = f.without(&ws);
                for (_, b) in cases {
                    self.block(b, h.clone());
                }
                self.block(default, h.clone());
                Some(h)
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                let mut ws = Writes::of_block(env, try_body);
                ws.list.push(Write::Stack(EXCEPTION_REG));
                // a handler can be entered from anywhere in the try body
                let h = f.without(&ws);
                let mut out = self.block(try_body, f);
                for c in catches {
                    let o = self.block(&c.body, h.clone());
                    out = meet_opt(out, o);
                }
                out
            }
            StructuredStmt::Block(body) => self.block(body, f),
            StructuredStmt::Labeled { label, body } => {
                let mut ws = Writes::default();
                walk_structured(body, 0, &mut |n, _| ws.node(env, n));
                let h = f.without(&ws);
                let out = self.structured(body, f);
                if breaks_to(body, *label) {
                    meet_opt(out, Some(h))
                } else {
                    out
                }
            }
            StructuredStmt::Break
            | StructuredStmt::BreakLabel(_)
            | StructuredStmt::Continue
            | StructuredStmt::ContinueLabel(_) => None,
            StructuredStmt::Return(e) => {
                if let Some(e) = e {
                    self.expr(e, &mut f);
                }
                None
            }
            StructuredStmt::ReturnBool(c) => {
                self.cond(c, f);
                None
            }
            StructuredStmt::Throw(e) => {
                self.expr(e, &mut f);
                None
            }
            // not analysed: nothing inside is marked safe, and nothing is known after it
            StructuredStmt::Dispatch { .. } => Some(Facts::default()),
        }
    }

    /// `while (cond) body` / `for (; cond; step) body`
    fn top_tested_loop(
        &mut self,
        cond: &IrCondition,
        body: &[StructuredStmt],
        step: Option<&IrStmt>,
        entry: Facts,
    ) -> Option<Facts> {
        let env = self.env;
        let mut ws = Writes::of_block(env, body);
        walk_cond(cond, 0, &mut |n, _| ws.node(env, n));
        if let Some(s) = step {
            walk_stmt(s, 0, &mut |n, _| ws.node(env, n));
        }
        // the facts that hold at the top of every iteration
        let mut h = entry.without(&ws);
        if !ws.everything {
            self.counters(cond, body, step, &entry, &ws, &mut h);
        }
        let (t, exit) = self.cond(cond, h.clone());
        self.block(body, t);
        if let Some(s) = step {
            // reached from the end of the body and from every `continue`
            let mut x = h.clone();
            self.stmt(s, &mut x);
        }
        if breaks_out(body) {
            // every `break` has at least `h`, and so does the normal exit
            Some(h)
        } else {
            Some(exit)
        }
    }

    /// Facts a loop counter keeps at the top of every iteration.
    fn counters(
        &self,
        cond: &IrCondition,
        body: &[StructuredStmt],
        step: Option<&IrStmt>,
        entry: &Facts,
        ws: &Writes,
        h: &mut Facts,
    ) {
        let mut cs = Vec::new();
        conjuncts(cond, &mut cs);
        for c in cs {
            let IrCondition::IntCmp { op, lhs, rhs } = c else {
                continue;
            };
            // `i < n`: an `i` that starts at 0 or more and only ever gets `+ 1` after this test
            // (so it never passes `n <= MAX_INT`) stays at 0 or more
            let up = match (op, lhs, rhs) {
                (CmpOp::Lt, IrExpr::Local(l, _), _) | (CmpOp::Gt, _, IrExpr::Local(l, _)) => {
                    Some(*l)
                }
                _ => None,
            };
            if let Some(l) = up
                && entry.nonneg(&Key::Local(l), 0)
                && single_step(l, cond, body, step) == Some(1)
            {
                h.add(Fact::NonNeg(Key::Local(l)));
            }
            // `i >= 0`: an `i` that only ever gets `- 1` after this test (so it never wraps) stays
            // below whatever it started below
            let down = match (op, lhs, rhs) {
                (CmpOp::Ge, IrExpr::Local(l, _), IrExpr::IntConst(0))
                | (CmpOp::Gt, IrExpr::Local(l, _), IrExpr::IntConst(-1))
                | (CmpOp::Le, IrExpr::IntConst(0), IrExpr::Local(l, _))
                | (CmpOp::Lt, IrExpr::IntConst(-1), IrExpr::Local(l, _)) => Some(*l),
                _ => None,
            };
            if let Some(l) = down
                && single_step(l, cond, body, step) == Some(-1)
            {
                let lk = Key::Local(l);
                let kept = |k: &Key| !ws.list.iter().any(|w| k.hit_by(w));
                for fact in &entry.0 {
                    let bound = match fact {
                        Fact::Lt(x, n) if *x == lk => Some(n.clone()),
                        Fact::Ok(a, x) if *x == lk => Some(Key::Len(Box::new(a.clone()))),
                        _ => None,
                    };
                    if let Some(n) = bound
                        && kept(&n)
                    {
                        h.add(Fact::Lt(lk.clone(), n));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_ir::{ArrayElemType, IrType};

    fn local(slot: u16) -> LocalVar {
        LocalVar {
            slot,
            bucket: TypeBucket::Int,
        }
    }
    fn arr_local(slot: u16) -> LocalVar {
        LocalVar {
            slot,
            bucket: TypeBucket::Ref,
        }
    }
    fn int(slot: u16) -> IrExpr {
        IrExpr::Local(local(slot), IrType::Int)
    }
    fn arr(slot: u16) -> IrExpr {
        IrExpr::Local(arr_local(slot), IrType::Array(Box::new(ArrayElemType::Int)))
    }
    fn c(v: i32) -> IrExpr {
        IrExpr::IntConst(v)
    }
    fn field(name: &str) -> MemberRef {
        MemberRef {
            owner: "M".into(),
            name: name.into(),
            descriptor: "[I".into(),
            is_interface: false,
        }
    }
    fn this_field(name: &str) -> IrExpr {
        IrExpr::GetField {
            field: field(name),
            receiver: Box::new(IrExpr::This("M".into())),
            ty: IrType::Array(Box::new(ArrayElemType::Int)),
        }
    }
    fn bin(op: BinOp, a: IrExpr, b: IrExpr) -> IrExpr {
        IrExpr::BinOp {
            op,
            lhs: Box::new(a),
            rhs: Box::new(b),
            ty: IrType::Int,
        }
    }
    fn load(a: IrExpr, i: IrExpr) -> IrExpr {
        IrExpr::ArrayLoad {
            elem: ArrayElemType::Int,
            array: Box::new(a),
            index: Box::new(i),
        }
    }
    fn store(a: IrExpr, i: IrExpr, v: IrExpr) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::ArrayStore {
            elem: ArrayElemType::Int,
            array: a,
            index: i,
            value: v,
        })
    }
    fn set(slot: u16, v: IrExpr) -> IrStmt {
        IrStmt::AssignLocal {
            dst: local(slot),
            value: v,
        }
    }
    fn lt(a: IrExpr, b: IrExpr) -> IrCondition {
        IrCondition::IntCmp {
            op: CmpOp::Lt,
            lhs: a,
            rhs: b,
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
    fn for_up(i: u16, bound: IrExpr, body: Vec<StructuredStmt>) -> StructuredStmt {
        StructuredStmt::For {
            init: Some(Box::new(set(i, c(0)))),
            cond: lt(int(i), bound),
            step: Some(Box::new(set(i, bin(BinOp::IAdd, int(i), c(1))))),
            body,
        }
    }
    fn analyse(body: &[StructuredStmt]) -> SafeAccesses {
        find_safe_accesses(body, "M", &BTreeSet::new(), &HashMap::new())
    }
    /// The stores of a body, in order, and whether each is safe.
    fn stores(body: &[StructuredStmt]) -> Vec<bool> {
        let safe = analyse(body);
        let mut out = Vec::new();
        walk_block(body, 0, &mut |n, _| {
            if let Node::Stmt(s @ IrStmt::ArrayStore { .. }) = n {
                out.push(safe.store(s));
            }
        });
        out
    }
    fn loads(body: &[StructuredStmt]) -> Vec<bool> {
        let safe = analyse(body);
        let mut out = Vec::new();
        walk_block(body, 0, &mut |n, _| {
            if let Node::Expr(e @ IrExpr::ArrayLoad { .. }) = n {
                out.push(safe.load(e));
            }
        });
        out
    }

    fn obj(slot: u16) -> IrExpr {
        IrExpr::Local(arr_local(slot), IrType::Ref("Base".into()))
    }
    fn cast(x: IrExpr) -> IrExpr {
        IrExpr::CheckCast {
            expr: Box::new(x),
            target: IrType::Ref("Sub".into()),
        }
    }
    fn use_cast(x: IrExpr) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::Expr(cast(x)))
    }
    fn is_sub(x: IrExpr, op: CmpOp) -> IrCondition {
        IrCondition::IntCmp {
            op,
            lhs: IrExpr::InstanceOf {
                expr: Box::new(x),
                target: IrType::Ref("Sub".into()),
            },
            rhs: c(0),
        }
    }
    /// The casts of a body, in order, and whether each is known not to fail.
    fn known_casts(body: &[StructuredStmt]) -> Vec<bool> {
        let safe = analyse(body);
        let mut out = Vec::new();
        walk_block(body, 0, &mut |n, _| {
            if let Node::Expr(e @ IrExpr::CheckCast { .. }) = n {
                out.push(safe.known_cast(e));
            }
        });
        out
    }

    #[test]
    fn a_repeated_cast_of_an_unchanged_value_cannot_fail() {
        // (Sub) a; (Sub) a; a = b; (Sub) a;
        let body = vec![
            use_cast(obj(1)),
            use_cast(obj(1)),
            StructuredStmt::Ir(IrStmt::AssignLocal {
                dst: arr_local(1),
                value: obj(2),
            }),
            use_cast(obj(1)),
        ];
        assert_eq!(known_casts(&body), vec![false, true, false]);
    }

    #[test]
    fn a_cast_inside_an_instanceof_test_cannot_fail() {
        // if (a instanceof Sub) (Sub) a; else (Sub) a;   if (!(a instanceof Sub)) {} else (Sub) a;
        let body = vec![
            StructuredStmt::If {
                cond: is_sub(obj(1), CmpOp::Ne),
                then_body: vec![use_cast(obj(1))],
                else_body: vec![use_cast(obj(1))],
            },
            StructuredStmt::If {
                cond: is_sub(obj(2), CmpOp::Eq),
                then_body: vec![],
                else_body: vec![use_cast(obj(2))],
            },
        ];
        assert_eq!(known_casts(&body), vec![true, false, true]);
    }

    #[test]
    fn a_call_ends_what_is_known_of_a_field_but_not_of_a_local() {
        // (Sub) this.f; (Sub) a; f(); (Sub) this.f; (Sub) a;
        let f = || IrExpr::GetField {
            field: field("f"),
            receiver: Box::new(IrExpr::This("M".into())),
            ty: IrType::Ref("Base".into()),
        };
        let body = vec![
            use_cast(f()),
            use_cast(obj(1)),
            call(),
            use_cast(f()),
            use_cast(obj(1)),
        ];
        assert_eq!(known_casts(&body), vec![false, false, false, true]);
    }

    #[test]
    fn a_store_after_a_load_of_the_same_element_is_safe() {
        // for (i = 0; i < this.count; i++) this.vertexX[i] = this.vertexX[i] + arg;
        let body = vec![for_up(
            1,
            IrExpr::GetField {
                field: field("count"),
                receiver: Box::new(IrExpr::This("M".into())),
                ty: IrType::Int,
            },
            vec![store(
                this_field("vertexX"),
                int(1),
                bin(BinOp::IAdd, load(this_field("vertexX"), int(1)), int(2)),
            )],
        )];
        assert_eq!(loads(&body), vec![false]);
        assert_eq!(stores(&body), vec![true]);
    }

    #[test]
    fn a_call_between_load_and_store_keeps_the_check_for_fields_but_not_locals() {
        let body = vec![
            StructuredStmt::Ir(set(1, load(this_field("data"), int(2)))),
            call(),
            store(this_field("data"), int(2), c(0)),
            StructuredStmt::Ir(set(3, load(arr(4), int(2)))),
            call(),
            store(arr(4), int(2), c(0)),
        ];
        assert_eq!(stores(&body), vec![false, true]);
    }

    #[test]
    fn writing_the_array_or_index_keeps_the_check() {
        let body = vec![
            StructuredStmt::Ir(set(1, load(arr(4), int(2)))),
            StructuredStmt::Ir(set(2, bin(BinOp::IAdd, int(2), c(1)))),
            store(arr(4), int(2), c(0)),
            StructuredStmt::Ir(set(1, load(this_field("data"), int(3)))),
            StructuredStmt::Ir(IrStmt::PutField {
                field: field("data"),
                receiver: IrExpr::This("M".into()),
                value: IrExpr::Null,
            }),
            store(this_field("data"), int(3), c(0)),
        ];
        assert_eq!(stores(&body), vec![false, false]);
    }

    #[test]
    fn loops_up_to_the_length_are_safe() {
        // for (i = 0; i < a.length; i++) a[i] = 0;
        let body = vec![for_up(
            1,
            IrExpr::ArrayLength(Box::new(arr(4))),
            vec![store(arr(4), int(1), c(0))],
        )];
        assert_eq!(stores(&body), vec![true]);
        // ... but not when the counter starts at an unknown value
        let mut from_param = body.clone();
        if let StructuredStmt::For { init, .. } = &mut from_param[0] {
            *init = Some(Box::new(set(1, int(9))));
        }
        assert_eq!(stores(&from_param), vec![false]);
        // ... nor when the body also changes it
        let mut twice = body.clone();
        if let StructuredStmt::For { body, .. } = &mut twice[0] {
            body.push(StructuredStmt::Ir(set(1, bin(BinOp::IAdd, int(1), c(1)))));
        }
        assert_eq!(stores(&twice), vec![false]);
        // ... nor when the array is replaced between the test and the access
        let mut replaced = body.clone();
        if let StructuredStmt::For { body, .. } = &mut replaced[0] {
            body.insert(
                0,
                StructuredStmt::Ir(IrStmt::AssignLocal {
                    dst: arr_local(4),
                    value: arr(7),
                }),
            );
        }
        assert_eq!(stores(&replaced), vec![false]);
        // (replacing it after the access is fine: the test runs again on the new array)
        let mut after = body.clone();
        if let StructuredStmt::For { body, .. } = &mut after[0] {
            body.push(StructuredStmt::Ir(IrStmt::AssignLocal {
                dst: arr_local(4),
                value: arr(7),
            }));
        }
        assert_eq!(stores(&after), vec![true]);
    }

    #[test]
    fn a_new_array_knows_its_length() {
        // a = new int[n]; for (i = 0; i < n; i++) a[i] = 0;
        let body = vec![
            StructuredStmt::Ir(IrStmt::AssignLocal {
                dst: arr_local(4),
                value: IrExpr::NewArray {
                    elem: ArrayElemType::Int,
                    length: Box::new(int(5)),
                },
            }),
            for_up(5 + 1, int(5), vec![store(arr(4), int(6), c(0))]),
        ];
        assert_eq!(stores(&body), vec![true]);
    }

    #[test]
    fn fixed_field_length_follows_the_array_into_a_loop() {
        let table = IrExpr::GetStatic {
            field: field("table"),
            ty: arr(4).ty(),
        };
        let body = vec![
            StructuredStmt::Ir(IrStmt::AssignLocal {
                dst: arr_local(4),
                value: table.clone(),
            }),
            call(),
            for_up(1, c(4), vec![store(arr(4), int(1), c(0))]),
            store(table.clone(), c(4), c(0)),
            store(table, c(-1), c(0)),
            store(this_field("unknown"), c(0), c(0)),
        ];
        let lengths = [(("M".into(), "table".into(), "[I".into()), 4)].into();
        let safe = find_safe_accesses(&body, "M", &BTreeSet::new(), &lengths);
        let mut stores = Vec::new();
        walk_block(&body, 0, &mut |node, _| {
            if let Node::Stmt(s @ IrStmt::ArrayStore { .. }) = node {
                stores.push(safe.store(s));
            }
        });
        assert_eq!(stores, [true, false, false, false]);
    }

    #[test]
    fn a_static_store_runs_its_initializer_after_evaluating_the_array_load() {
        let write = |value| {
            StructuredStmt::Ir(IrStmt::PutStatic {
                field: int_field("L", "count", "I"),
                value,
            })
        };
        let data = || this_field("data");
        let body = vec![
            StructuredStmt::If {
                cond: ne0(int(1)),
                then_body: vec![write(c(0))],
                else_body: vec![],
            },
            store(data(), int(2), c(0)),
            write(load(data(), int(2))),
            store(data(), int(2), c(0)),
            write(load(data(), int(2))),
            store(data(), int(2), c(0)),
        ];
        let safe = find_safe_accesses(&body, "M", &["L".into()].into(), &HashMap::new());
        let mut safe_accesses = Vec::new();
        walk_block(&body, 0, &mut |node, _| match node {
            Node::Stmt(s @ IrStmt::ArrayStore { .. }) => safe_accesses.push(safe.store(s)),
            Node::Expr(e @ IrExpr::ArrayLoad { .. }) => safe_accesses.push(safe.load(e)),
            _ => {}
        });
        // The first unconditional putstatic may replace this.data between the RHS load
        // and the following store. The second putstatic can only update L.count.
        assert_eq!(safe_accesses, [false, true, false, true, true]);
    }

    #[test]
    fn a_static_initializer_can_replace_the_array_which_supplied_its_first_store() {
        let field = int_field("L", "saved", "[I");
        let save = || {
            StructuredStmt::Ir(IrStmt::PutStatic {
                field: field.clone(),
                value: this_field("data"),
            })
        };
        let saved = || IrExpr::GetStatic {
            field: field.clone(),
            ty: arr(4).ty(),
        };
        let body = vec![
            save(),
            store(saved(), int(2), c(0)),
            store(this_field("data"), int(2), c(0)),
            save(),
            store(saved(), int(2), c(0)),
        ];
        let safe = find_safe_accesses(&body, "M", &["L".into()].into(), &HashMap::new());
        let mut stores = Vec::new();
        walk_block(&body, 0, &mut |node, _| {
            if let Node::Stmt(s @ IrStmt::ArrayStore { .. }) = node {
                stores.push(safe.store(s));
            }
        });
        assert_eq!(stores, [false, false, true]);
    }

    #[test]
    fn a_count_down_from_the_length_is_safe() {
        // for (i = a.length - 1; i >= 0; i--) a[i] = 0;
        let body = vec![StructuredStmt::For {
            init: Some(Box::new(set(
                1,
                bin(BinOp::ISub, IrExpr::ArrayLength(Box::new(arr(4))), c(1)),
            ))),
            cond: IrCondition::IntCmp {
                op: CmpOp::Ge,
                lhs: int(1),
                rhs: c(0),
            },
            step: Some(Box::new(set(1, bin(BinOp::IAdd, int(1), c(-1))))),
            body: vec![store(arr(4), int(1), c(0))],
        }];
        assert_eq!(stores(&body), vec![true]);
    }

    #[test]
    fn guards_and_masks_against_known_lengths() {
        // a = new int[256]; if (x >= 0 && x < a.length) a[x] = 0; a[y & 255] = 0; a[y & 256] = 0;
        let body = vec![
            StructuredStmt::Ir(IrStmt::AssignLocal {
                dst: arr_local(4),
                value: IrExpr::NewArray {
                    elem: ArrayElemType::Int,
                    length: Box::new(c(256)),
                },
            }),
            StructuredStmt::If {
                cond: IrCondition::And(
                    Box::new(IrCondition::IntCmp {
                        op: CmpOp::Ge,
                        lhs: int(1),
                        rhs: c(0),
                    }),
                    Box::new(lt(int(1), IrExpr::ArrayLength(Box::new(arr(4))))),
                ),
                then_body: vec![store(arr(4), int(1), c(0))],
                else_body: vec![store(arr(4), int(1), c(1))],
            },
            store(arr(4), bin(BinOp::IAnd, int(2), c(255)), c(0)),
            store(arr(4), bin(BinOp::IAnd, int(2), c(256)), c(0)),
        ];
        assert_eq!(stores(&body), vec![true, false, true, false]);
    }

    #[test]
    fn the_array_is_read_before_a_call_in_the_index() {
        // this.a[f()] after a check of this.a[...]: the call may replace this.a, and the access
        // uses the old array, so a fact learnt after the call must not count
        let call_expr = IrExpr::Invoke {
            kind: lazarus_ir::InvokeKind::Static,
            method: field("f"),
            receiver: None,
            args: vec![],
            ret_ty: IrType::Int,
        };
        let body = vec![store(
            this_field("a"),
            int(1),
            bin(BinOp::IAdd, call_expr, load(this_field("a"), int(1))),
        )];
        // the load comes after the call and proves nothing about the array read before it
        assert_eq!(stores(&body), vec![false]);
    }

    #[test]
    fn facts_meet_at_joins() {
        let body = vec![
            StructuredStmt::If {
                cond: lt(int(1), c(3)),
                then_body: vec![StructuredStmt::Ir(set(9, load(arr(4), int(2))))],
                else_body: vec![],
            },
            store(arr(4), int(2), c(0)),
            StructuredStmt::If {
                cond: lt(int(1), c(3)),
                then_body: vec![StructuredStmt::Ir(set(9, load(arr(4), int(3))))],
                else_body: vec![StructuredStmt::Return(None)],
            },
            store(arr(4), int(3), c(0)),
        ];
        assert_eq!(stores(&body), vec![false, true]);
    }

    fn ne0(e: IrExpr) -> IrCondition {
        IrCondition::IntCmp {
            op: CmpOp::Ne,
            lhs: e,
            rhs: c(0),
        }
    }
    fn ge(a: IrExpr, b: IrExpr) -> IrCondition {
        IrCondition::IntCmp {
            op: CmpOp::Ge,
            lhs: a,
            rhs: b,
        }
    }
    fn new_int_array_in(slot: u16, n: i32) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::AssignLocal {
            dst: arr_local(slot),
            value: IrExpr::NewArray {
                elem: ArrayElemType::Int,
                length: Box::new(c(n)),
            },
        })
    }
    fn int_field(owner: &str, name: &str, desc: &str) -> MemberRef {
        MemberRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
            is_interface: false,
        }
    }
    fn this_int(name: &str) -> IrExpr {
        IrExpr::GetField {
            field: int_field("M", name, "I"),
            receiver: Box::new(IrExpr::This("M".into())),
            ty: IrType::Int,
        }
    }
    /// `L: do { for (k = 0; k < m; k++) if (y != 0) continue L; i = 0; } while (cond)`, with `i`
    /// unknown before the loop: `continue L` reaches the condition with that `i`.
    fn do_while_with_inner_continue(cond: IrCondition) -> StructuredStmt {
        StructuredStmt::Labeled {
            label: 0,
            body: Box::new(StructuredStmt::DoWhile {
                body: vec![
                    for_up(
                        3,
                        int(4),
                        vec![StructuredStmt::If {
                            cond: ne0(int(5)),
                            then_body: vec![StructuredStmt::ContinueLabel(0)],
                            else_body: vec![],
                        }],
                    ),
                    StructuredStmt::Ir(set(1, c(0))),
                ],
                cond,
            }),
        }
    }

    #[test]
    fn a_labeled_continue_reaches_a_do_while_condition() {
        let body = vec![
            StructuredStmt::Ir(set(1, int(7))),
            new_int_array_in(2, 4),
            do_while_with_inner_continue(ne0(load(arr(2), int(1)))),
        ];
        assert_eq!(loads(&body), vec![false]);
        // ... and what it brings there leaves the loop
        let body = vec![
            StructuredStmt::Ir(set(1, int(7))),
            new_int_array_in(2, 4),
            do_while_with_inner_continue(ne0(int(6))),
            store(arr(2), int(1), c(0)),
        ];
        assert_eq!(stores(&body), vec![false]);
    }

    #[test]
    fn a_lazy_initializer_inside_an_expression_can_change_what_it_read_before() {
        // x = this.n & L.M: L's initializer may set this.n after it was read, so `x == this.n & L.M`
        // must not outlive the expression
        let lazy: BTreeSet<String> = ["L".to_string()].into();
        let lazy_m = IrExpr::GetStatic {
            field: int_field("L", "M", "I"),
            ty: IrType::Int,
        };
        let guarded = |then: StructuredStmt| StructuredStmt::If {
            cond: ge(this_int("n"), c(0)),
            then_body: vec![StructuredStmt::If {
                cond: lt(int(1), IrExpr::ArrayLength(Box::new(arr(2)))),
                then_body: vec![then],
                else_body: vec![],
            }],
            else_body: vec![],
        };
        let assigned = vec![
            StructuredStmt::Ir(set(1, bin(BinOp::IAnd, this_int("n"), lazy_m.clone()))),
            guarded(store(arr(2), int(1), c(0))),
        ];
        let compared = vec![StructuredStmt::If {
            cond: IrCondition::IntCmp {
                op: CmpOp::Eq,
                lhs: int(1),
                rhs: bin(BinOp::IAnd, this_int("n"), lazy_m),
            },
            then_body: vec![guarded(store(arr(2), int(1), c(0)))],
            else_body: vec![],
        }];
        for body in [assigned, compared] {
            let safe = find_safe_accesses(&body, "M", &lazy, &HashMap::new());
            let mut out = Vec::new();
            walk_block(&body, 0, &mut |n, _| {
                if let Node::Stmt(s @ IrStmt::ArrayStore { .. }) = n {
                    out.push(safe.store(s));
                }
            });
            assert_eq!(out, vec![false]);
        }
    }

    #[test]
    fn a_boolean_field_does_not_hold_the_int_stored_into_it() {
        // this.flag = -1 is emitted as `this.flag = (-1 !== 0)` and reads back as 1
        let flag = int_field("M", "flag", "Z");
        let get_flag = IrExpr::GetField {
            field: flag.clone(),
            receiver: Box::new(IrExpr::This("M".into())),
            ty: IrType::Int,
        };
        let body = vec![
            new_int_array_in(2, 1),
            StructuredStmt::Ir(IrStmt::PutField {
                field: flag,
                receiver: IrExpr::This("M".into()),
                value: c(-1),
            }),
            StructuredStmt::If {
                cond: ge(get_flag.clone(), c(0)),
                then_body: vec![store(arr(2), get_flag, c(0))],
                else_body: vec![],
            },
        ];
        assert_eq!(stores(&body), vec![false]);
    }
}
