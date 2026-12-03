//! Recover the element type lost by the erased Iterable.iterator and Iterator.next signatures.

use super::{Arg, Generics, Loc, MethodKey};
use lazarus_classfile::{ClassFile, MemberRef};
use lazarus_ir::{CmpOp, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, IrType};
use std::collections::{HashMap, HashSet};

pub const ITERATOR: &str = "java/util/Iterator";
const ITERABLE: &str = "java/lang/Iterable";
const FACTORY: &str = "()Ljava/util/Iterator;";
const NEXT: &str = "()Ljava/lang/Object;";

impl Generics {
    pub(super) fn iterator_read_is_guarded(&self, k: &MethodKey, e: &IrExpr) -> bool {
        let IrExpr::Invoke {
            method,
            receiver: Some(r),
            ..
        } = e
        else {
            return true;
        };
        if method.name != "next" || method.descriptor != NEXT {
            return true;
        }
        if method.owner != ITERATOR && !self.iterator_views.contains(&method.owner) {
            return true;
        }
        // Inside the view, narrowed_type can at most remove a check against the node bound.
        matches!(r.as_ref(), IrExpr::This(_))
            || location(k, r).is_some_and(|l| self.guarded_iterators.contains(&l))
    }

    pub(super) fn iterator_arg<'a>(
        &'a self,
        key: &MethodKey,
        value: &IrExpr,
        temps: &'a HashMap<u32, Arg>,
    ) -> Option<&'a Arg> {
        match value.ty() {
            IrType::Ref(c) if c == ITERATOR || self.typed_iterator_interface(&c, ITERATOR) => {
                self.expr_arg(key, value, temps)
            }
            _ => None,
        }
    }

    pub fn typed_iterator_interface(&self, class: &str, interface: &str) -> bool {
        match interface {
            ITERATOR => self.iterator_views.contains(class),
            ITERABLE => {
                self.parametric_returns
                    .contains(&(class.into(), "iterator".into(), FACTORY.into()))
            }
            _ => false,
        }
    }
}

fn key(m: &IrMethod) -> MethodKey {
    (
        m.class_name.clone(),
        m.method_name.clone(),
        m.descriptor.clone(),
    )
}

fn returns(m: &IrMethod) -> impl Iterator<Item = &IrExpr> {
    m.blocks.iter().filter_map(|b| match &b.terminator {
        IrTerminator::Return(Some(v)) => Some(v),
        _ => None,
    })
}

fn assignment<'a>(m: &IrMethod, k: &MethodKey, s: &'a IrStmt) -> Option<(Loc, &'a IrExpr)> {
    match s {
        IrStmt::AssignLocal { dst, value }
            if !m
                .params
                .iter()
                .any(|p| p.slot == dst.slot && p.ir_type.bucket() == dst.bucket) =>
        {
            Some((Loc::Local(k.clone(), *dst), value))
        }
        IrStmt::AssignTemp { id, value, .. } => Some((Loc::Temp(k.clone(), *id), value)),
        IrStmt::AssignStackReg { reg, value, .. } => Some((Loc::Stack(k.clone(), *reg), value)),
        _ => None,
    }
}

fn location(k: &MethodKey, e: &IrExpr) -> Option<Loc> {
    match e {
        IrExpr::Local(l, _) => Some(Loc::Local(k.clone(), *l)),
        IrExpr::Temp(id, _) => Some(Loc::Temp(k.clone(), *id)),
        IrExpr::StackReg(r, _) => Some(Loc::Stack(k.clone(), *r)),
        IrExpr::GetField {
            field, receiver, ..
        } if matches!(&**receiver, IrExpr::This(_)) => Some(Loc::Field(
            field.owner.clone(),
            field.name.clone(),
            field.descriptor.clone(),
        )),
        _ => None,
    }
}

/// The dummy node (or bucket array) and the links which the collection's constructor
/// initializes. Other node-typed fields can be independent cursors or unrelated nodes.
#[derive(Default)]
struct ListLayout {
    heads: HashSet<MemberRef>,
    links: HashSet<MemberRef>,
}

impl ListLayout {
    fn observe_ctor(&mut self, m: &IrMethod, bound: &str) {
        // Dup often saves both the bucket array and the new node in temporaries.
        fn origin<'a>(
            k: &MethodKey,
            defs: &HashMap<Loc, Option<&'a IrExpr>>,
            mut e: &'a IrExpr,
        ) -> &'a IrExpr {
            let mut seen = HashSet::new();
            while let Some(l) = location(k, e)
                && !matches!(l, Loc::Field(..))
                && let Some(Some(v)) = defs.get(&l)
                && seen.insert(l)
            {
                e = v;
            }
            e
        }

        let k = key(m);
        let mut defs = HashMap::new();
        for s in m.blocks.iter().flat_map(|b| &b.stmts) {
            if let Some((loc, value)) = assignment(m, &k, s) {
                defs.entry(loc)
                    .and_modify(|v| *v = None)
                    .or_insert(Some(value));
            }
        }
        let is_node = |e: &IrExpr| matches!(origin(&k, &defs, e), IrExpr::NewObject { class, .. } if class == bound);
        for s in m.blocks.iter().flat_map(|b| &b.stmts) {
            match s {
                IrStmt::PutField {
                    field,
                    receiver: IrExpr::This(_),
                    value,
                } if field.owner == m.class_name && is_node(value) => {
                    self.heads.insert(field.clone());
                }
                IrStmt::ArrayStore { array, value, .. } if is_node(value) => {
                    if let IrExpr::GetField {
                        field, receiver, ..
                    } = origin(&k, &defs, array)
                        && field.owner == m.class_name
                        && matches!(receiver.as_ref(), IrExpr::This(_))
                    {
                        self.heads.insert(field.clone());
                    }
                }
                IrStmt::PutField {
                    field,
                    receiver,
                    value,
                } if field.owner == bound && receiver == value => {
                    self.links.insert(field.clone());
                }
                _ => {}
            }
        }
    }
}

/// A raw Iterator can return arbitrary objects. Trace a view's cursor back through its
/// assignments and node links to the container of T. Allocations and foreign inputs stop
/// the proof, even when their erased JVM class is the same as the node bound.
struct Cursor<'a> {
    g: &'a Generics,
    bound: &'a str,
    layout: &'a ListLayout,
    defs: HashMap<Loc, Vec<(MethodKey, &'a IrExpr)>>,
}

impl Cursor<'_> {
    /// A list head or an indexed bucket head belonging to this view's T-container.
    fn is_head(&self, k: &MethodKey, e: &IrExpr) -> bool {
        if !matches!(e.ty(), IrType::Ref(n) if n == self.bound) {
            return false;
        }
        let storage = match e {
            IrExpr::ArrayLoad { array, .. } => array.as_ref(),
            other => other,
        };
        let held = |key: &MethodKey, v: &IrExpr| {
            matches!(v, IrExpr::GetField { field, receiver, .. }
            if self.layout.heads.len() == 1 && self.layout.heads.contains(field)
                && matches!(receiver.as_ref(), IrExpr::GetField { receiver: view, .. } if matches!(view.as_ref(), IrExpr::This(_)))
                && self.g.expr_arg(key, receiver, &HashMap::new()) == Some(&Arg::Var))
        };
        held(k, storage)
            || location(k, storage)
                .and_then(|l| self.defs.get(&l))
                .is_some_and(|defs| defs.iter().all(|(key, v)| held(key, v)))
    }

    fn from_view(&self, k: &MethodKey, e: &IrExpr, valid: &HashSet<Loc>) -> bool {
        let temps = HashMap::new();
        if self.g.is_var_expr(k, e, &temps) || self.is_head(k, e) {
            return true;
        }
        if let Some(loc) = location(k, e) {
            return valid.contains(&loc);
        }
        match e {
            IrExpr::GetField {
                field,
                receiver,
                ty: IrType::Ref(n),
            } if n == self.bound && self.layout.links.contains(field) => {
                self.from_view(k, receiver, valid)
            }
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => self.from_view(k, then_expr, valid) && self.from_view(k, else_expr, valid),
            _ => false,
        }
    }

    /// An intrusive cursor may still point to the sentinel. Every path returning it must
    /// have passed the end test, returned a known element, or replaced it with null.
    fn checked_returns(&self, m: &IrMethod, valid: &HashSet<Loc>) -> bool {
        let Some(entry) = m.blocks.first() else {
            return false;
        };
        if m.blocks.iter().any(|b| !b.exception_edges.is_empty()) {
            return false;
        }
        let k = key(m);
        let blocks: HashMap<_, _> = m.blocks.iter().map(|b| (b.id, b)).collect();
        let mut incoming = HashMap::from([(entry.id, HashSet::<Loc>::new())]);
        let mut todo = vec![entry.id];
        let element = |v: &IrExpr, known: &HashSet<Loc>| {
            self.g.is_var_expr(&k, v, &HashMap::new())
                || location(&k, v).is_some_and(|l| known.contains(&l))
        };
        while let Some(id) = todo.pop() {
            let b = blocks[&id];
            let mut known = incoming[&id].clone();
            for s in &b.stmts {
                let write = assignment(m, &k, s);
                let copy = write.as_ref().is_some_and(|(_, v)| element(v, &known));
                // A call or a heap write can change the cursor field. Copies in locals survive.
                if !write
                    .as_ref()
                    .is_some_and(|(_, v)| location(&k, v).is_some() || matches!(v, IrExpr::Null))
                {
                    known.retain(|l| !matches!(l, Loc::Field(..)));
                }
                if let Some((dst, _)) = write {
                    if copy {
                        known.insert(dst);
                    } else {
                        known.remove(&dst);
                    }
                }
            }
            if let IrTerminator::Return(Some(v)) = &b.terminator
                && !element(v, &known)
            {
                return false;
            }
            known.retain(|l| !matches!(l, Loc::Field(..)));
            let mut checked = None;
            if let IrTerminator::CondBranch {
                cond: IrCondition::RefCmp { eq, lhs, rhs },
                true_target,
                false_target,
            } = &b.terminator
                && true_target != false_target
                && pure_reference_test(lhs)
                && pure_reference_test(rhs)
            {
                let candidate = if self.is_head(&k, lhs) {
                    Some(rhs)
                } else if self.is_head(&k, rhs) {
                    Some(lhs)
                } else {
                    None
                };
                if let Some(v) = candidate
                    && self.from_view(&k, v, valid)
                    && let Some(l) = location(&k, v)
                {
                    checked = Some((if *eq { *false_target } else { *true_target }, l));
                }
            }
            for succ in b.terminator.successors() {
                let mut facts = known.clone();
                if let Some((edge, loc)) = &checked
                    && *edge == succ
                {
                    facts.insert(loc.clone());
                }
                if let Some(old) = incoming.get_mut(&succ) {
                    let before = old.len();
                    old.retain(|l| facts.contains(l));
                    if old.len() == before {
                        continue;
                    }
                } else {
                    incoming.insert(succ, facts);
                }
                todo.push(succ);
            }
        }
        true
    }
}

fn pure_reference_test(e: &IrExpr) -> bool {
    let mut pure = true;
    lazarus_ir::temps::visit_exprs_pub(e, &mut |v| {
        pure &= matches!(
            v,
            IrExpr::Local(..)
                | IrExpr::Temp(..)
                | IrExpr::StackReg(..)
                | IrExpr::This(_)
                | IrExpr::GetField { .. }
                | IrExpr::ArrayLoad { .. }
                | IrExpr::BinOp { .. }
                | IrExpr::UnOp { .. }
                | IrExpr::IntConst(_)
                | IrExpr::LongConst(_)
        );
    });
    pure
}

fn typed_next(
    g: &Generics,
    methods: &[IrMethod],
    next: &IrMethod,
    bound: &str,
    layout: &ListLayout,
    foreign_writes: &HashSet<(String, String, String)>,
) -> bool {
    let mut cursor = Cursor {
        g,
        bound,
        layout,
        defs: HashMap::new(),
    };
    let descriptor = format!("L{bound};");
    for m in methods.iter().filter(|m| !m.is_static) {
        let k = key(m);
        for s in m.blocks.iter().flat_map(|b| &b.stmts) {
            let def = match s {
                IrStmt::PutField {
                    field,
                    receiver: IrExpr::This(_),
                    value,
                } if field.owner == next.class_name
                    && field.descriptor == descriptor
                    && !foreign_writes.contains(&(
                        field.owner.clone(),
                        field.name.clone(),
                        descriptor.clone(),
                    )) =>
                {
                    Some((
                        Loc::Field(field.owner.clone(), field.name.clone(), descriptor.clone()),
                        value,
                    ))
                }
                _ => assignment(m, &k, s),
            };
            if let Some((loc, value)) = def {
                cursor.defs.entry(loc).or_default().push((k.clone(), value));
            }
        }
    }
    // Cursors advance through their own links. Eliminate any cycle with an unknown input.
    let mut valid: HashSet<_> = cursor.defs.keys().cloned().collect();
    loop {
        let before = valid.len();
        let old = valid.clone();
        valid.retain(|loc| {
            cursor.defs[loc]
                .iter()
                .all(|(k, v)| cursor.from_view(k, v, &old))
        });
        if valid.len() == before {
            break;
        }
    }
    returns(next).next().is_some() && cursor.checked_returns(next, &valid)
}

pub(super) fn infer(
    g: &mut Generics,
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    views: &HashMap<String, String>,
) {
    let candidates: HashSet<_> = classes
        .iter()
        .filter(|c| {
            views.contains_key(&c.this_class)
                && g.bound.contains_key(&c.this_class)
                && c.interfaces.iter().any(|i| i == ITERATOR)
        })
        .map(|c| c.this_class.as_str())
        .collect();
    if candidates.is_empty() {
        return;
    }
    let mut layouts = HashMap::<String, ListLayout>::new();
    let mut foreign_writes = HashSet::new();
    for m in methods.iter().flatten() {
        if m.method_name == "<init>"
            && let Some(bound) = g.bound.get(&m.class_name)
        {
            layouts
                .entry(m.class_name.clone())
                .or_default()
                .observe_ctor(m, bound);
        }
        for s in m.blocks.iter().flat_map(|b| &b.stmts) {
            if let IrStmt::PutField {
                field, receiver, ..
            } = s
                && candidates.contains(field.owner.as_str())
                && (m.class_name != field.owner || !matches!(receiver, IrExpr::This(_)))
            {
                foreign_writes.insert((
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                ));
            }
        }
    }
    for (c, ms) in classes.iter().zip(methods) {
        if !candidates.contains(c.this_class.as_str()) {
            continue;
        }
        let mut held = c
            .fields
            .iter()
            .filter(|f| !f.access_flags.is_static())
            .filter_map(|f| {
                let owner = f.descriptor.strip_prefix('L')?.strip_suffix(';')?;
                layouts
                    .get(owner)
                    .filter(|_| g.bound.get(owner) == g.bound.get(&c.this_class))
            });
        if let Some(layout) = held.next()
            && held.next().is_none()
            && let Some(next) = ms
                .iter()
                .find(|m| !m.is_static && m.method_name == "next" && m.descriptor == NEXT)
            && typed_next(g, ms, next, &views[&c.this_class], layout, &foreign_writes)
        {
            g.iterator_views.insert(c.this_class.clone());
            g.elem_returns.insert(key(next));
        }
    }
    for (c, ms) in classes.iter().zip(methods) {
        if !g.bound.contains_key(&c.this_class) {
            continue;
        }
        for m in ms
            .iter()
            .filter(|m| !m.is_static && m.method_name == "iterator" && m.descriptor == FACTORY)
        {
            // Every returned view must take this collection as its T-container parameter.
            if returns(m).next().is_some()
                && returns(m).all(|v| {
                    let IrExpr::NewObject {
                        class,
                        ctor_desc,
                        args,
                    } = v
                    else {
                        return false;
                    };
                    let ctor = (class.clone(), "<init>".into(), ctor_desc.clone());
                    matches!(args.as_slice(), [IrExpr::This(_)])
                        && g.typed_iterator_interface(class, ITERATOR)
                        && g.bound.get(class) == g.bound.get(&c.this_class)
                        && g.args.get(&Loc::Local(
                            ctor,
                            lazarus_ir::LocalVar {
                                slot: 1,
                                bucket: lazarus_ir::TypeBucket::Ref,
                            },
                        )) == Some(&Arg::Var)
                })
            {
                let k = key(m);
                g.args.insert(Loc::Return(k.clone()), Arg::Var);
                g.parametric_returns.insert(k);
            }
        }
    }
    g.elem_returns
        .insert((ITERATOR.into(), "next".into(), NEXT.into()));
    for m in methods.iter().flatten() {
        infer_locals(g, m);
    }
}

/// An erased iterator local takes an argument only when all its incoming values agree.
fn infer_locals(g: &mut Generics, m: &IrMethod) {
    let k = key(m);
    let mut defs = HashMap::<Loc, Vec<&IrExpr>>::new();
    for s in m.blocks.iter().flat_map(|b| &b.stmts) {
        let ty = match s {
            IrStmt::AssignLocal { dst, .. } => m.locals.get(dst),
            IrStmt::AssignTemp { ty, .. } => Some(ty),
            IrStmt::AssignStackReg { reg, .. } => m.stack_regs.get(reg),
            _ => None,
        };
        if matches!(ty, Some(IrType::Ref(c)) if c == ITERATOR)
            && let Some((loc, value)) = assignment(m, &k, s)
            && !matches!(value, IrExpr::Null)
        {
            defs.entry(loc).or_default().push(value);
        }
    }
    let temps = HashMap::new();
    let mut fresh = HashSet::new();
    loop {
        let before = defs.len();
        defs.retain(|loc, values| {
            let Some(a) = g.iterator_arg(&k, values[0], &temps) else {
                return true;
            };
            if !values
                .iter()
                .all(|v| g.iterator_arg(&k, v, &temps) == Some(a))
            {
                return true;
            }
            g.args.insert(loc.clone(), a.clone());
            if values.iter().all(|v| {
                matches!(v, IrExpr::Invoke { method, .. }
                if method.name == "iterator" && method.descriptor == FACTORY
                    && g.typed_iterator_interface(&method.owner, ITERABLE))
            }) {
                fresh.insert(loc.clone());
            }
            false
        });
        if defs.len() == before {
            break;
        }
    }
    if !fresh.is_empty() {
        find_guarded_reads(g, m, &k, &fresh);
    }
}

/// Some bucket iterators can expose a dummy node if next is called repeatedly past the end.
/// Only discard a JVM cast when every use of this fresh iterator is a hasNext test or its
/// single guarded read. Copies, escapes, unchecked reads and extra incoming edges keep the cast.
fn find_guarded_reads(g: &mut Generics, m: &IrMethod, k: &MethodKey, fresh: &HashSet<Loc>) {
    let mut predecessors = HashMap::<u32, usize>::new();
    let mut guards = HashMap::new();
    let mut uses = HashMap::<Loc, usize>::new();
    let mut allowed = HashMap::<Loc, usize>::new();
    for b in &m.blocks {
        for succ in b
            .terminator
            .successors()
            .into_iter()
            .chain(b.exception_edges.iter().map(|e| e.handler_block))
        {
            *predecessors.entry(succ).or_default() += 1;
        }
        if let IrTerminator::CondBranch {
            cond:
                IrCondition::IntCmp {
                    op: op @ (CmpOp::Eq | CmpOp::Ne),
                    lhs,
                    rhs: IrExpr::IntConst(0),
                },
            true_target,
            false_target,
        } = &b.terminator
            && true_target != false_target
            && let IrExpr::Invoke {
                method,
                receiver: Some(r),
                ..
            } = lhs
            && method.owner == ITERATOR
            && method.name == "hasNext"
            && method.descriptor == "()Z"
            && let Some(l) = location(k, r).filter(|l| fresh.contains(l))
        {
            *allowed.entry(l.clone()).or_default() += 1;
            guards.insert(
                if *op == CmpOp::Ne {
                    *true_target
                } else {
                    *false_target
                },
                l,
            );
        }
    }
    for b in &m.blocks {
        let guard = guards.get(&b.id).filter(|l| {
            predecessors.get(&b.id) == Some(&1)
                && !b
                    .stmts
                    .iter()
                    .any(|s| assignment(m, k, s).is_some_and(|(dst, _)| dst == **l))
        });
        let mut reads = 0;
        for root in b
            .stmts
            .iter()
            .flat_map(crate::fields::stmt_exprs)
            .chain(crate::fields::term_exprs(&b.terminator))
        {
            lazarus_ir::temps::visit_exprs_pub(root, &mut |e| {
                if let Some(l) = location(k, e).filter(|l| fresh.contains(l)) {
                    *uses.entry(l).or_default() += 1;
                }
                if let IrExpr::Invoke {
                    method,
                    receiver: Some(r),
                    ..
                } = e
                    && method.owner == ITERATOR
                    && method.name == "next"
                    && method.descriptor == NEXT
                    && guard.is_some_and(|l| location(k, r).as_ref() == Some(l))
                {
                    reads += 1;
                }
            });
        }
        if reads == 1
            && let Some(l) = guard
        {
            *allowed.entry(l.clone()).or_default() += 1;
        }
    }
    g.guarded_iterators.extend(
        uses.into_iter()
            .filter_map(|(l, n)| (allowed.get(&l) == Some(&n)).then_some(l)),
    );
}
