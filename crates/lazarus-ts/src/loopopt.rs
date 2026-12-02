//! Array work in loops: one check before a loop, then its elements kept in locals.
//!
//! Java code works on shared arrays element by element. A model rotation subtracts the pivot from
//! `vertexX[v]`, `vertexY[v]` and `vertexZ[v]`, rotates them through the same elements and adds
//! the pivot back, reading `sine[angle]` for every vertex. A hand-written port keeps the vertex in
//! locals. The engine cannot do that itself: any two arrays might be the same object, so a store
//! through one may change what a read through another returns.
//!
//! An innermost loop that makes no calls (`hoist::is_quiet`), whose body is plain statements and
//! `if`s, and whose arrays are variables it does not assign, gets a second copy. The copy runs
//! when a check before the loop holds, and the original loop otherwise:
//!
//! - every array the loop stores into is a different object from every other array of its
//!   element type the loop uses, and
//! - every element the loop reads at a fixed index (a variable it does not assign, or a
//!   constant) from an array it never stores into exists: the array is not null and the index
//!   is in range.
//!
//! In the copy:
//!
//! - such fixed elements are read once, before the loop;
//! - a value stored into `a[i]` is kept in a local, which later reads of `a[i]` in the same
//!   iteration use, until `i` is assigned or `a` is stored into at another index; after an `if`,
//!   only what both branches keep stays known;
//! - a store into `a[i]` is dropped when, on every path through the rest of the iteration,
//!   another store into `a[i]` comes before anything that could throw or read `a`, and the
//!   dropped store could not throw itself (`a[i]` was read or stored earlier in the iteration).
//!   Every iteration still ends with its arrays up to date, so the loop condition, the next
//!   iteration and the code after the loop see the same memory as before.
//!
//! Only `int`, `long` and `double` elements are kept in locals: a store into a smaller integer
//! or a `float` array converts the value, which a local would not.

use std::collections::{BTreeMap, BTreeSet};

use lazarus_cfg::StructuredStmt;
use lazarus_ir::temps::{stmt_exprs_mut, visit_exprs_mut, visit_exprs_pub};
use lazarus_ir::{ArrayElemType, BinOp, CmpOp, IrCondition, IrExpr, IrStmt, IrType, LocalVar};

use crate::hoist::{
    for_each_child_body, has_dispatch, is_constructor_call, is_pure_jdk_call, is_quiet, max_temp,
};

/// A variable an array or an index is held in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Var {
    Local(LocalVar),
    Temp(u32),
}

fn var_of(e: &IrExpr) -> Option<Var> {
    match e {
        IrExpr::Local(lv, _) => Some(Var::Local(*lv)),
        IrExpr::Temp(id, _) => Some(Var::Temp(*id)),
        _ => None,
    }
}

/// An index: a variable or a constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Index {
    Var(Var),
    Const(i32),
}

/// One element: the variable holding the array, and the index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    root: Var,
    index: Index,
}

/// Element types a local holds exactly as the array would.
fn kept(elem: &ArrayElemType) -> bool {
    matches!(
        elem,
        ArrayElemType::Int | ArrayElemType::Long | ArrayElemType::Double
    )
}

/// Primitive element types: an array of one is never an array of another.
fn primitive(elem: &ArrayElemType) -> bool {
    !matches!(elem, ArrayElemType::Ref(_) | ArrayElemType::Array(_))
}

/// Gives the innermost array loops of a structured method their checked fast copy; returns how
/// many loops were changed. `is_constructor`: only loops after the `super(...)`/`this(...)` call.
pub fn optimize_array_loops(
    body: &mut Vec<StructuredStmt>,
    this_class: &str,
    lazy: &BTreeSet<String>,
    is_constructor: bool,
) -> usize {
    if has_dispatch(body) {
        return 0;
    }
    let mut next_temp = max_temp(body).map_or(0, |t| t + 1);
    let mut count = 0;
    let cx = Cx { this_class, lazy };
    if is_constructor {
        let Some(at) = body.iter().position(is_constructor_call) else {
            return 0;
        };
        let mut tail = body.split_off(at + 1);
        cx.walk(&mut tail, &mut next_temp, &mut count);
        body.append(&mut tail);
    } else {
        cx.walk(body, &mut next_temp, &mut count);
    }
    count
}

struct Cx<'a> {
    this_class: &'a str,
    lazy: &'a BTreeSet<String>,
}

impl Cx<'_> {
    fn walk(&self, stmts: &mut [StructuredStmt], next_temp: &mut u32, count: &mut usize) {
        for s in stmts.iter_mut() {
            let innermost = match s {
                StructuredStmt::While { body, .. }
                | StructuredStmt::For { body, .. }
                | StructuredStmt::DoWhile { body, .. } => plain(body),
                _ => false,
            };
            if innermost {
                if is_quiet(s, self.this_class, self.lazy)
                    && let Some(new) = transform(s, next_temp)
                {
                    *s = new;
                    *count += 1;
                }
                continue;
            }
            for_each_child_body(s, &mut |b| self.walk(b, next_temp, count));
        }
    }
}

/// A body of plain statements and `if`s.
fn plain(stmts: &[StructuredStmt]) -> bool {
    stmts.iter().all(|s| match s {
        StructuredStmt::Ir(_) => true,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => plain(then_body) && plain(else_body),
        _ => false,
    })
}

fn stmt_exprs(st: &IrStmt) -> Vec<&IrExpr> {
    match st {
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

fn cond_exprs<'a>(c: &'a IrCondition, out: &mut Vec<&'a IrExpr>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            out.push(lhs);
            out.push(rhs);
        }
        IrCondition::IsNull { expr, .. } => out.push(expr),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_exprs(a, out);
            cond_exprs(b, out);
        }
    }
}

fn visit_cond_mut(c: &mut IrCondition, f: &mut dyn FnMut(&mut IrExpr)) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            visit_exprs_mut(lhs, f);
            visit_exprs_mut(rhs, f);
        }
        IrCondition::IsNull { expr, .. } => visit_exprs_mut(expr, f),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            visit_cond_mut(a, f);
            visit_cond_mut(b, f);
        }
    }
}

/// Every statement and condition of a plain body.
fn collect<'a>(
    stmts: &'a [StructuredStmt],
    irs: &mut Vec<&'a IrStmt>,
    conds: &mut Vec<&'a IrCondition>,
) {
    for s in stmts {
        match s {
            StructuredStmt::Ir(ir) => irs.push(ir),
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                conds.push(cond);
                collect(then_body, irs, conds);
                collect(else_body, irs, conds);
            }
            _ => {}
        }
    }
}

/// An array access in the body: element type, array, index, whether it stores.
struct Access {
    elem: ArrayElemType,
    array: IrExpr,
    index: IrExpr,
    store: bool,
}

fn transform(s: &StructuredStmt, next_temp: &mut u32) -> Option<StructuredStmt> {
    let (body, cond, init, step) = match s {
        StructuredStmt::While { cond, body } | StructuredStmt::DoWhile { body, cond } => {
            (body, cond, None, None)
        }
        StructuredStmt::For {
            init,
            cond,
            step,
            body,
        } => (body, cond, init.as_deref(), step.as_deref()),
        _ => return None,
    };
    if matches!(step, Some(IrStmt::ArrayStore { .. })) {
        return None;
    }

    let mut body_irs: Vec<&IrStmt> = Vec::new();
    let mut body_conds: Vec<&IrCondition> = Vec::new();
    collect(body, &mut body_irs, &mut body_conds);
    let body_exprs: Vec<&IrExpr> = {
        let mut es: Vec<&IrExpr> = body_irs.iter().flat_map(|st| stmt_exprs(st)).collect();
        for c in &body_conds {
            cond_exprs(c, &mut es);
        }
        es
    };

    // Variables the loop assigns, and those it changes inside an expression (`i++`).
    let mut assigned: BTreeSet<Var> = BTreeSet::new();
    let mut stepped: BTreeSet<Var> = BTreeSet::new();
    let mut loop_exprs: Vec<&IrExpr> = body_exprs.clone();
    cond_exprs(cond, &mut loop_exprs);
    for st in body_irs.iter().copied().chain(init).chain(step) {
        match st {
            IrStmt::AssignLocal { dst, .. } => {
                assigned.insert(Var::Local(*dst));
            }
            IrStmt::AssignTemp { id, .. } => {
                assigned.insert(Var::Temp(*id));
            }
            _ => {}
        }
        if !body_irs.iter().any(|b| std::ptr::eq(*b, st)) {
            loop_exprs.extend(stmt_exprs(st));
        }
    }
    for e in loop_exprs {
        visit_exprs_pub(e, &mut |x| {
            if let IrExpr::PostIncLocal { var, .. } = x {
                assigned.insert(Var::Local(*var));
                stepped.insert(Var::Local(*var));
            }
        });
    }
    let root = |a: &IrExpr| var_of(a).filter(|v| !assigned.contains(v));
    let fixed = |i: &IrExpr| match i {
        IrExpr::IntConst(c) if *c >= 0 => Some(Index::Const(*c)),
        _ => var_of(i).filter(|v| !assigned.contains(v)).map(Index::Var),
    };

    // The body's array accesses.
    let mut accesses: Vec<Access> = Vec::new();
    for st in &body_irs {
        if let IrStmt::ArrayStore {
            elem, array, index, ..
        } = st
        {
            accesses.push(Access {
                elem: elem.clone(),
                array: array.clone(),
                index: index.clone(),
                store: true,
            });
        }
    }
    for e in &body_exprs {
        visit_exprs_pub(e, &mut |x| {
            if let IrExpr::ArrayLoad { elem, array, index } = x {
                accesses.push(Access {
                    elem: elem.clone(),
                    array: (**array).clone(),
                    index: (**index).clone(),
                    store: false,
                });
            }
        });
    }

    // Arrays stored into, and every array of each element type stored into.
    let mut stored: BTreeSet<Var> = BTreeSet::new();
    let mut stored_types: BTreeSet<ArrayElemType> = BTreeSet::new();
    let mut sample: BTreeMap<Var, IrExpr> = BTreeMap::new();
    for a in accesses.iter().filter(|a| a.store && primitive(&a.elem)) {
        // a store through anything but such a variable could be into any array of its type
        let r = root(&a.array)?;
        stored.insert(r);
        stored_types.insert(a.elem.clone());
    }
    let mut roots_of: BTreeMap<ArrayElemType, BTreeSet<Var>> = BTreeMap::new();
    let mut type_of: BTreeMap<Var, ArrayElemType> = BTreeMap::new();
    for a in accesses.iter().filter(|a| primitive(&a.elem)) {
        match root(&a.array) {
            Some(r) => {
                if type_of
                    .insert(r, a.elem.clone())
                    .is_some_and(|t| t != a.elem)
                {
                    return None;
                }
                roots_of.entry(a.elem.clone()).or_default().insert(r);
                sample.entry(r).or_insert_with(|| a.array.clone());
            }
            None if stored_types.contains(&a.elem) => return None,
            None => {}
        }
        if let Some(v) = var_of(&a.index) {
            sample.entry(v).or_insert_with(|| a.index.clone());
        }
    }

    // Fixed elements of arrays the loop never stores into.
    let mut hoists: BTreeMap<(Var, Index), (u32, ArrayElemType)> = BTreeMap::new();
    for a in accesses
        .iter()
        .filter(|a| !a.store && primitive(&a.elem) && a.elem != ArrayElemType::Boolean)
    {
        if let Some(r) = root(&a.array)
            && !stored.contains(&r)
            && let Some(ix) = fixed(&a.index)
        {
            hoists.entry((r, ix)).or_insert_with(|| {
                let id = *next_temp;
                *next_temp += 1;
                (id, a.elem.clone())
            });
        }
    }

    // The check before the loop.
    let mut checks: Vec<IrCondition> = Vec::new();
    let mut pairs: BTreeSet<(Var, Var)> = BTreeSet::new();
    for (elem, roots) in &roots_of {
        if !stored_types.contains(elem) {
            continue;
        }
        for s in roots.iter().filter(|r| stored.contains(r)) {
            for r in roots.iter().filter(|r| *r != s) {
                pairs.insert(if s < r { (*s, *r) } else { (*r, *s) });
            }
        }
    }
    for (a, b) in &pairs {
        checks.push(IrCondition::RefCmp {
            eq: false,
            lhs: sample[a].clone(),
            rhs: sample[b].clone(),
        });
    }
    let index_expr = |ix: &Index| match ix {
        Index::Const(c) => IrExpr::IntConst(*c),
        Index::Var(v) => sample[v].clone(),
    };
    // each array and index checked once; the checks run in order, so each later one relies on them
    let mut not_null: BTreeSet<Var> = BTreeSet::new();
    let mut not_negative: BTreeSet<Var> = BTreeSet::new();
    for (r, ix) in hoists.keys() {
        let arr = sample[r].clone();
        if not_null.insert(*r) {
            checks.push(IrCondition::IsNull {
                is_null: false,
                expr: arr.clone(),
            });
        }
        if let Index::Var(v) = ix
            && not_negative.insert(*v)
        {
            checks.push(IrCondition::IntCmp {
                op: CmpOp::Ge,
                lhs: index_expr(ix),
                rhs: IrExpr::IntConst(0),
            });
        }
        checks.push(IrCondition::IntCmp {
            op: CmpOp::Lt,
            lhs: index_expr(ix),
            rhs: IrExpr::ArrayLength(Box::new(arr)),
        });
    }

    // The copy: fixed elements from temps, then stores followed into later reads, then dead
    // stores dropped.
    let mut fast = body.clone();
    let mut hoisted_sites = 0usize;
    replace_in_body(&mut fast, &mut |x| {
        let found = match x {
            IrExpr::ArrayLoad { elem, array, index } => match (root(array), fixed(index)) {
                (Some(r), Some(ix)) => hoists
                    .get(&(r, ix))
                    .map(|(id, _)| IrExpr::Temp(*id, elem.to_ir_type())),
                _ => None,
            },
            _ => None,
        };
        if let Some(t) = found {
            *x = t;
            hoisted_sites += 1;
        }
    });
    let mut fw = Forward {
        assigned: &assigned,
        stepped: &stepped,
        shadows: BTreeMap::new(),
        next_temp,
        followed: 0,
    };
    let mut nodes = fw.block(fast, &mut State::default())?;
    let followed = fw.followed;
    let (_, dropped) = drop_dead_stores(&mut nodes, BTreeSet::new());
    if hoisted_sites + followed + dropped < 3 {
        return None;
    }

    let fast_body = lower(nodes);
    let fast_loop = match s {
        StructuredStmt::While { cond, .. } => StructuredStmt::While {
            cond: cond.clone(),
            body: fast_body,
        },
        StructuredStmt::DoWhile { cond, .. } => StructuredStmt::DoWhile {
            body: fast_body,
            cond: cond.clone(),
        },
        StructuredStmt::For {
            init, cond, step, ..
        } => StructuredStmt::For {
            init: init.clone(),
            cond: cond.clone(),
            step: step.clone(),
            body: fast_body,
        },
        _ => return None,
    };
    if checks.is_empty() {
        return Some(fast_loop);
    }
    let mut then_body: Vec<StructuredStmt> = Vec::new();
    let mut reads: Vec<(&(Var, Index), &(u32, ArrayElemType))> = hoists.iter().collect();
    reads.sort_by_key(|(_, (id, _))| *id);
    for ((r, ix), (id, elem)) in reads {
        then_body.push(StructuredStmt::Ir(IrStmt::AssignTemp {
            id: *id,
            ty: elem.to_ir_type(),
            value: IrExpr::ArrayLoad {
                elem: elem.clone(),
                array: Box::new(sample[r].clone()),
                index: Box::new(index_expr(ix)),
            },
        }));
    }
    then_body.push(fast_loop);
    let mut checks = checks.into_iter().rev();
    let last = checks.next()?;
    let cond = checks.fold(last, |acc, c| IrCondition::And(Box::new(c), Box::new(acc)));
    Some(StructuredStmt::If {
        cond,
        then_body,
        else_body: vec![s.clone()],
    })
}

fn replace_in_body(stmts: &mut [StructuredStmt], f: &mut dyn FnMut(&mut IrExpr)) {
    for s in stmts {
        match s {
            StructuredStmt::Ir(ir) => {
                for e in stmt_exprs_mut(ir) {
                    visit_exprs_mut(e, f);
                }
            }
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                visit_cond_mut(cond, f);
                replace_in_body(then_body, f);
                replace_in_body(else_body, f);
            }
            _ => {}
        }
    }
}

/// What is known at a point of an iteration.
#[derive(Clone, Default)]
struct State {
    /// elements whose value a temp holds
    known: BTreeMap<Key, u32>,
    /// elements read or stored on every path so far: accessing them again cannot throw
    accessed: BTreeSet<Key>,
}

/// What a statement or condition does that matters to dropping stores before it.
#[derive(Default)]
struct Fx {
    /// something in it could throw
    throws: bool,
    /// arrays it reads from memory
    reads: BTreeSet<Var>,
    /// the variable it assigns
    assigns: Option<Var>,
}

enum Node {
    Plain(IrStmt, Fx),
    Store {
        stmt: IrStmt,
        key: Key,
        throws: bool,
        dropped: bool,
    },
    If {
        cond: IrCondition,
        fx: Fx,
        then_body: Vec<Node>,
        else_body: Vec<Node>,
    },
}

struct Forward<'a> {
    assigned: &'a BTreeSet<Var>,
    stepped: &'a BTreeSet<Var>,
    /// the temp holding each element, one per element for the whole loop
    shadows: BTreeMap<Key, u32>,
    next_temp: &'a mut u32,
    /// reads replaced by a temp
    followed: usize,
}

impl Forward<'_> {
    fn root(&self, a: &IrExpr) -> Option<Var> {
        var_of(a).filter(|v| !self.assigned.contains(v))
    }

    fn key(&self, elem: &ArrayElemType, array: &IrExpr, index: &IrExpr) -> Option<Key> {
        if !kept(elem) {
            return None;
        }
        let index = match index {
            IrExpr::IntConst(c) => Index::Const(*c),
            _ => Index::Var(var_of(index).filter(|v| !self.stepped.contains(v))?),
        };
        Some(Key {
            root: self.root(array)?,
            index,
        })
    }

    fn block(&mut self, stmts: Vec<StructuredStmt>, st: &mut State) -> Option<Vec<Node>> {
        let mut out = Vec::new();
        for s in stmts {
            match s {
                StructuredStmt::Ir(ir) => self.stmt(ir, st, &mut out),
                StructuredStmt::If {
                    mut cond,
                    then_body,
                    else_body,
                } => {
                    let mut fx = Fx::default();
                    let mut acc = Vec::new();
                    self.cond(&mut cond, false, st, &mut fx, &mut acc);
                    st.accessed.extend(acc);
                    let mut a = st.clone();
                    let mut b = st.clone();
                    let then_body = self.block(then_body, &mut a)?;
                    let else_body = self.block(else_body, &mut b)?;
                    st.known = a
                        .known
                        .into_iter()
                        .filter(|(k, v)| b.known.get(k) == Some(v))
                        .collect();
                    st.accessed = a.accessed.intersection(&b.accessed).copied().collect();
                    out.push(Node::If {
                        cond,
                        fx,
                        then_body,
                        else_body,
                    });
                }
                _ => return None,
            }
        }
        Some(out)
    }

    fn stmt(&mut self, mut ir: IrStmt, st: &mut State, out: &mut Vec<Node>) {
        let mut fx = Fx::default();
        let mut acc = Vec::new();
        if let IrStmt::ArrayStore {
            elem,
            array,
            index,
            value,
        } = &mut ir
        {
            self.expr(array, false, st, &mut fx, &mut acc);
            self.expr(index, false, st, &mut fx, &mut acc);
            self.expr(value, false, st, &mut fx, &mut acc);
            st.accessed.extend(acc);
            let key = self.key(elem, array, index);
            // a store at another index may be into the same element
            if let Some(r) = self.root(array) {
                st.known.retain(|k, _| k.root != r || Some(*k) == key);
            }
            let Some(key) = key else {
                fx.throws = true;
                out.push(Node::Plain(ir, fx));
                return;
            };
            let throws = !st.accessed.contains(&key);
            let ty = elem.to_ir_type();
            let id = *self.shadows.entry(key).or_insert_with(|| {
                let id = *self.next_temp;
                *self.next_temp += 1;
                id
            });
            let mut v = std::mem::replace(value, IrExpr::Temp(id, ty.clone()));
            if ty == IrType::Int {
                // the array would hold it as a 32-bit integer
                v = IrExpr::BinOp {
                    op: BinOp::IOr,
                    lhs: Box::new(v),
                    rhs: Box::new(IrExpr::IntConst(0)),
                    ty: IrType::Int,
                };
            }
            out.push(Node::Plain(IrStmt::AssignTemp { id, ty, value: v }, fx));
            out.push(Node::Store {
                stmt: ir,
                key,
                throws,
                dropped: false,
            });
            st.known.insert(key, id);
            st.accessed.insert(key);
            return;
        }
        match &mut ir {
            IrStmt::AssignLocal { dst, value } => {
                self.expr(value, false, st, &mut fx, &mut acc);
                fx.assigns = Some(Var::Local(*dst));
            }
            IrStmt::AssignTemp { id, value, .. } => {
                self.expr(value, false, st, &mut fx, &mut acc);
                fx.assigns = Some(Var::Temp(*id));
            }
            IrStmt::AssignStackReg { value, .. }
            | IrStmt::PutStatic { value, .. }
            | IrStmt::Expr(value) => {
                self.expr(value, false, st, &mut fx, &mut acc);
            }
            IrStmt::PutField {
                receiver, value, ..
            } => {
                self.expr(receiver, false, st, &mut fx, &mut acc);
                self.expr(value, false, st, &mut fx, &mut acc);
                if !matches!(receiver, IrExpr::This(_)) {
                    fx.throws = true;
                }
            }
            IrStmt::MonitorEnter(_) | IrStmt::MonitorExit(_) | IrStmt::ArrayStore { .. } => {
                fx.throws = true
            }
        }
        st.accessed.extend(acc);
        if let Some(v) = fx.assigns {
            st.known.retain(|k, _| k.index != Index::Var(v));
            st.accessed.retain(|k| k.index != Index::Var(v));
        }
        out.push(Node::Plain(ir, fx));
    }

    /// Replaces reads of known elements in `e`; `cond`: `e` may not be evaluated (a branch of a
    /// `?:` or the right side of `&&`/`||`), so what it reads is not known to exist after.
    fn expr(&mut self, e: &mut IrExpr, cond: bool, st: &State, fx: &mut Fx, acc: &mut Vec<Key>) {
        let mut replace: Option<IrExpr> = None;
        match e {
            IrExpr::ArrayLoad { elem, array, index } => {
                self.expr(array, cond, st, fx, acc);
                self.expr(index, cond, st, fx, acc);
                match self.key(elem, array, index) {
                    Some(key) => {
                        if let Some(&id) = st.known.get(&key) {
                            replace = Some(IrExpr::Temp(id, elem.to_ir_type()));
                        } else {
                            if !st.accessed.contains(&key) {
                                fx.throws = true;
                            }
                            fx.reads.insert(key.root);
                            if !cond {
                                acc.push(key);
                            }
                        }
                    }
                    None => {
                        fx.throws = true;
                        if let Some(r) = self.root(array) {
                            fx.reads.insert(r);
                        }
                    }
                }
            }
            IrExpr::ArrayLength(x) => {
                self.expr(x, cond, st, fx, acc);
                let seen = self
                    .root(x)
                    .is_some_and(|r| st.accessed.iter().any(|k| k.root == r));
                if !seen {
                    fx.throws = true;
                }
            }
            IrExpr::BinOp { op, lhs, rhs, .. } => {
                self.expr(lhs, cond, st, fx, acc);
                self.expr(rhs, cond, st, fx, acc);
                let divides = matches!(op, BinOp::IDiv | BinOp::IRem | BinOp::LDiv | BinOp::LRem);
                let nonzero = matches!(**rhs, IrExpr::IntConst(c) if c != 0)
                    || matches!(**rhs, IrExpr::LongConst(c) if c != 0);
                if divides && !nonzero {
                    fx.throws = true;
                }
            }
            IrExpr::UnOp { operand, .. } | IrExpr::InstanceOf { expr: operand, .. } => {
                self.expr(operand, cond, st, fx, acc);
            }
            IrExpr::GetField { receiver, .. } | IrExpr::PostIncField { receiver, .. } => {
                self.expr(receiver, cond, st, fx, acc);
                if !matches!(**receiver, IrExpr::This(_)) {
                    fx.throws = true;
                }
            }
            IrExpr::CheckCast { expr: x, .. } | IrExpr::NewArray { length: x, .. } => {
                self.expr(x, cond, st, fx, acc);
                fx.throws = true;
            }
            IrExpr::Invoke { .. } => {
                let pure = is_pure_jdk_call(e);
                let IrExpr::Invoke {
                    method,
                    receiver,
                    args,
                    ..
                } = e
                else {
                    unreachable!()
                };
                if let Some(r) = receiver {
                    self.expr(r, cond, st, fx, acc);
                }
                for a in args.iter_mut() {
                    self.expr(a, cond, st, fx, acc);
                }
                let exact = method.name.ends_with("Exact")
                    || matches!(method.name.as_str(), "floorDiv" | "floorMod");
                if !pure || exact {
                    fx.throws = true;
                }
            }
            IrExpr::NewExternal { args, .. }
            | IrExpr::NewObject { args, .. }
            | IrExpr::StringConcat(args)
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::MultiANewArray { dims: args, .. } => {
                for a in args.iter_mut() {
                    self.expr(a, cond, st, fx, acc);
                }
                fx.throws = true;
            }
            IrExpr::Ternary {
                cond: c,
                then_expr,
                else_expr,
                ..
            } => {
                self.cond(c, cond, st, fx, acc);
                self.expr(then_expr, true, st, fx, acc);
                self.expr(else_expr, true, st, fx, acc);
            }
            IrExpr::Alloc(_) => fx.throws = true,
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
            | IrExpr::PostIncStatic { .. }
            | IrExpr::PostIncLocal { .. } => {}
        }
        if let Some(t) = replace {
            *e = t;
            self.followed += 1;
        }
    }

    fn cond(
        &mut self,
        c: &mut IrCondition,
        cond: bool,
        st: &State,
        fx: &mut Fx,
        acc: &mut Vec<Key>,
    ) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                self.expr(lhs, cond, st, fx, acc);
                self.expr(rhs, cond, st, fx, acc);
            }
            IrCondition::IsNull { expr, .. } => self.expr(expr, cond, st, fx, acc),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                self.cond(a, cond, st, fx, acc);
                self.cond(b, true, st, fx, acc);
            }
        }
    }
}

/// Marks the stores a later store of the same element makes dead, from the end of the iteration
/// back. `later`: the elements stored after this point, on every path, before anything that could
/// throw or read their array. Returns what holds at the start, and how many stores were dropped.
fn drop_dead_stores(nodes: &mut [Node], mut later: BTreeSet<Key>) -> (BTreeSet<Key>, usize) {
    let mut dropped = 0;
    for n in nodes.iter_mut().rev() {
        match n {
            Node::Plain(_, fx) => apply(fx, &mut later),
            Node::Store {
                key,
                throws,
                dropped: d,
                ..
            } => {
                if !*throws && later.contains(key) {
                    *d = true;
                    dropped += 1;
                }
                if *throws {
                    later.clear();
                } else {
                    later.insert(*key);
                }
            }
            Node::If {
                fx,
                then_body,
                else_body,
                ..
            } => {
                let (a, da) = drop_dead_stores(then_body, later.clone());
                let (b, db) = drop_dead_stores(else_body, later.clone());
                dropped += da + db;
                later = a.intersection(&b).copied().collect();
                apply(fx, &mut later);
            }
        }
    }
    (later, dropped)
}

fn apply(fx: &Fx, later: &mut BTreeSet<Key>) {
    if fx.throws {
        later.clear();
        return;
    }
    later.retain(|k| !fx.reads.contains(&k.root));
    if let Some(v) = fx.assigns {
        later.retain(|k| k.index != Index::Var(v));
    }
}

fn lower(nodes: Vec<Node>) -> Vec<StructuredStmt> {
    let mut out = Vec::new();
    for n in nodes {
        match n {
            Node::Plain(ir, _) => out.push(StructuredStmt::Ir(ir)),
            Node::Store {
                stmt,
                dropped: false,
                ..
            } => out.push(StructuredStmt::Ir(stmt)),
            Node::Store { dropped: true, .. } => {}
            Node::If {
                cond,
                then_body,
                else_body,
                ..
            } => out.push(StructuredStmt::If {
                cond,
                then_body: lower(then_body),
                else_body: lower(else_body),
            }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::MemberRef;
    use lazarus_ir::TypeBucket;

    fn int_array() -> IrType {
        IrType::Array(Box::new(ArrayElemType::Int))
    }
    /// arrays are temps assigned before the loop
    fn arr(id: u32) -> IrExpr {
        IrExpr::Temp(id, int_array())
    }
    fn lv(slot: u16) -> LocalVar {
        LocalVar {
            slot,
            bucket: TypeBucket::Int,
        }
    }
    fn local(slot: u16) -> IrExpr {
        IrExpr::Local(lv(slot), IrType::Int)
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
    fn add(a: IrExpr, b: IrExpr) -> IrExpr {
        IrExpr::BinOp {
            op: BinOp::IAdd,
            lhs: Box::new(a),
            rhs: Box::new(b),
            ty: IrType::Int,
        }
    }
    fn set(slot: u16, v: IrExpr) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::AssignLocal {
            dst: lv(slot),
            value: v,
        })
    }
    /// for (i = 0; i < labels.length; i++) { body }, with i local 1 and labels temp 9
    fn each_label(body: Vec<StructuredStmt>) -> StructuredStmt {
        StructuredStmt::For {
            init: Some(Box::new(IrStmt::AssignLocal {
                dst: lv(1),
                value: IrExpr::IntConst(0),
            })),
            cond: IrCondition::IntCmp {
                op: CmpOp::Lt,
                lhs: local(1),
                rhs: IrExpr::ArrayLength(Box::new(arr(9))),
            },
            step: Some(Box::new(IrStmt::Expr(IrExpr::PostIncLocal {
                var: lv(1),
                delta: 1,
            }))),
            body,
        }
    }
    fn run(body: &mut Vec<StructuredStmt>) -> usize {
        optimize_array_loops(body, "M", &BTreeSet::new(), false)
    }
    fn stores(stmts: &[StructuredStmt]) -> usize {
        let mut irs = Vec::new();
        collect(stmts, &mut irs, &mut Vec::new());
        irs.into_iter()
            .filter(|s| matches!(s, IrStmt::ArrayStore { .. }))
            .count()
    }
    fn loads_of(stmts: &[StructuredStmt], id: u32) -> usize {
        let mut irs = Vec::new();
        let mut conds = Vec::new();
        collect(stmts, &mut irs, &mut conds);
        let mut es: Vec<&IrExpr> = irs.iter().flat_map(|s| stmt_exprs(s)).collect();
        for c in &conds {
            cond_exprs(c, &mut es);
        }
        let mut n = 0;
        for e in es {
            visit_exprs_pub(e, &mut |x| {
                if matches!(x, IrExpr::ArrayLoad { array, .. } if matches!(**array, IrExpr::Temp(t, _) if t == id))
                {
                    n += 1;
                }
            });
        }
        n
    }
    fn fast_loop(s: &StructuredStmt) -> &Vec<StructuredStmt> {
        match s {
            StructuredStmt::For { body, .. } => body,
            StructuredStmt::If { then_body, .. } => match then_body.last() {
                Some(StructuredStmt::For { body, .. }) => body,
                _ => panic!("the fast loop expected"),
            },
            _ => panic!("a loop expected"),
        }
    }

    /// A model rotation: v = labels[i]; x[v] += p; y[v] += p; if (a != 0) { s = sine[a];
    /// x[v] += s; y[v] += x[v]; } x[v] += p; y[v] += p. x temp 1, y temp 2, sine temp 3, p local 5,
    /// a local 6, v local 2.
    fn rotation() -> StructuredStmt {
        let v = || local(2);
        each_label(vec![
            set(2, load(arr(9), local(1))),
            store(arr(1), v(), add(load(arr(1), v()), local(5))),
            store(arr(2), v(), add(load(arr(2), v()), local(5))),
            StructuredStmt::If {
                cond: IrCondition::IntCmp {
                    op: CmpOp::Ne,
                    lhs: local(6),
                    rhs: IrExpr::IntConst(0),
                },
                then_body: vec![
                    set(3, load(arr(3), local(6))),
                    store(arr(1), v(), add(load(arr(1), v()), local(3))),
                    store(arr(2), v(), add(load(arr(2), v()), load(arr(1), v()))),
                ],
                else_body: vec![],
            },
            store(arr(1), v(), add(load(arr(1), v()), local(5))),
            store(arr(2), v(), add(load(arr(2), v()), local(5))),
        ])
    }

    #[test]
    fn a_rotation_reads_each_element_once_and_keeps_only_the_stores_it_needs() {
        let original = rotation();
        let mut body = vec![original.clone()];
        assert_eq!(run(&mut body), 1);
        let StructuredStmt::If {
            then_body,
            else_body,
            ..
        } = &body[0]
        else {
            panic!("a checked copy expected")
        };
        // the original loop runs when the check fails
        assert_eq!(else_body, &vec![original]);
        // sine[a] is read once, before the loop
        assert!(matches!(
            &then_body[0],
            StructuredStmt::Ir(IrStmt::AssignTemp {
                value: IrExpr::ArrayLoad { .. },
                ..
            })
        ));
        let fast = fast_loop(&body[0]);
        assert_eq!(loads_of(fast, 3), 0);
        // x and y are read once each; of six stores, the first store of x and the last two remain
        assert_eq!(loads_of(fast, 1), 1);
        assert_eq!(loads_of(fast, 2), 1);
        assert_eq!(stores(fast), 3);
    }

    #[test]
    fn a_store_before_something_that_can_throw_stays() {
        // x[v] = x[v]; x[v] = 1; t = y[i] (may be out of range); x[v] += t; x[v] += 1
        let body = each_label(vec![
            set(2, load(arr(9), local(1))),
            store(arr(1), local(2), load(arr(1), local(2))),
            store(arr(1), local(2), IrExpr::IntConst(1)),
            set(4, load(arr(2), local(1))),
            store(arr(1), local(2), add(load(arr(1), local(2)), local(4))),
            store(
                arr(1),
                local(2),
                add(load(arr(1), local(2)), IrExpr::IntConst(1)),
            ),
        ]);
        let mut stmts = vec![body];
        assert_eq!(run(&mut stmts), 1);
        let fast = fast_loop(&stmts[0]);
        // the store of 1 stays, as y[i] may throw after it, and so does the last; the others go
        assert_eq!(stores(fast), 2);
        assert_eq!(loads_of(fast, 1), 1);
    }

    #[test]
    fn a_fixed_element_of_an_array_never_stored_into_is_read_before_the_loop() {
        // the same loop reading y[w], w not assigned: y[w] is checked and read once before, so it
        // no longer throws inside, and only the last store of x stays
        let body = each_label(vec![
            set(2, load(arr(9), local(1))),
            store(arr(1), local(2), load(arr(1), local(2))),
            store(arr(1), local(2), IrExpr::IntConst(1)),
            set(4, load(arr(2), local(7))),
            store(arr(1), local(2), add(load(arr(1), local(2)), local(4))),
        ]);
        let mut stmts = vec![body];
        assert_eq!(run(&mut stmts), 1);
        let StructuredStmt::If { cond, .. } = &stmts[0] else {
            panic!("a checked copy expected")
        };
        let mut checked = Vec::new();
        cond_exprs(cond, &mut checked);
        assert!(
            checked
                .iter()
                .any(|e| matches!(e, IrExpr::ArrayLength(a) if **a == arr(2)))
        );
        let fast = fast_loop(&stmts[0]);
        assert_eq!(loads_of(fast, 2), 0);
        assert_eq!(stores(fast), 1);
    }

    #[test]
    fn a_loop_with_a_call_or_a_reassigned_array_is_left_alone() {
        let call = StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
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
        }));
        let StructuredStmt::For {
            init,
            cond,
            step,
            mut body,
        } = rotation()
        else {
            unreachable!()
        };
        body.push(call);
        let mut with_call = vec![StructuredStmt::For {
            init,
            cond,
            step,
            body,
        }];
        assert_eq!(run(&mut with_call), 0);

        let StructuredStmt::For {
            init,
            cond,
            step,
            mut body,
        } = rotation()
        else {
            unreachable!()
        };
        body.push(StructuredStmt::Ir(IrStmt::AssignTemp {
            id: 1,
            ty: int_array(),
            value: arr(2),
        }));
        let mut reassigned = vec![StructuredStmt::For {
            init,
            cond,
            step,
            body,
        }];
        assert_eq!(run(&mut reassigned), 0);
    }

    #[test]
    fn a_reassigned_index_ends_what_is_known() {
        // x[v] += 1; v = labels[i]; x[v] += 1 three times: the second v is another element
        let inc = || {
            store(
                arr(1),
                local(2),
                add(load(arr(1), local(2)), IrExpr::IntConst(1)),
            )
        };
        let body = each_label(vec![
            set(2, load(arr(9), local(1))),
            inc(),
            set(2, load(arr(9), local(1))),
            inc(),
            inc(),
            inc(),
        ]);
        let mut stmts = vec![body];
        assert_eq!(run(&mut stmts), 1);
        let fast = fast_loop(&stmts[0]);
        // each of the two elements is read from memory once; of the last three stores one stays
        assert_eq!(loads_of(fast, 1), 2);
        assert_eq!(stores(fast), 2);
    }
}
