//! Recover the element type lost by the erased Iterable.iterator and Iterator.next signatures.

mod buckets;
mod concrete;
mod list_bridges;
mod queues;

use super::{Arg, Generics, Loc, MethodKey};
use lazarus_classfile::{ClassFile, MemberRef};
use lazarus_ir::{
    CmpOp, IrBlock, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, IrType, LocalVar,
    TypeBucket,
};
use std::collections::{BTreeSet, HashMap, HashSet};

pub const ITERATOR: &str = "java/util/Iterator";
const LIST_ITERATOR: &str = "java/util/ListIterator";
const ITERABLE: &str = "java/lang/Iterable";
pub(super) const FACTORY: &str = "()Ljava/util/Iterator;";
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
        if self.iteration_aliases.get(&method.owner).copied() == Some(ITERATOR) {
            return false;
        }
        if method.owner != ITERATOR
            && !self.iterator_views.contains(&method.owner)
            && !self.iterator_parameter_contracts.contains(&method.owner)
        {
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
            IrType::Ref(c) if self.iterator_elements.contains_key(&c) => {
                self.iterator_elements.get(&c)
            }
            IrType::Ref(c) if c == ITERATOR || self.typed_iterator_interface(&c, ITERATOR) => {
                self.expr_arg(key, value, temps)
            }
            _ => None,
        }
    }

    pub fn typed_iterator_interface(&self, class: &str, interface: &str) -> bool {
        self.iterator_interface_arg(class, interface).is_some()
    }

    pub fn iterator_interface_arg(&self, class: &str, interface: &str) -> Option<&Arg> {
        let interface = self
            .iteration_aliases
            .get(interface)
            .copied()
            .unwrap_or(interface);
        if self.iteration_aliases.get(class).copied() == Some(interface) {
            return Some(&Arg::Var);
        }
        match interface {
            ITERATOR
                if self.iterator_views.contains(class)
                    || self.iterator_parameter_contracts.contains(class) =>
            {
                Some(&Arg::Var)
            }
            ITERATOR => self.iterator_elements.get(class),
            LIST_ITERATOR => self.list_iterator_elements.get(class),
            ITERABLE => self
                .iterator_factories
                .get(class)
                .or_else(|| self.list_declarations.get(class)),
            list_bridges::ARRAY_LIST => self.list_declarations.get(class),
            "java/util/AbstractQueue" | "java/util/Queue"
                if self.queue_contracts.contains(class) =>
            {
                Some(&Arg::Var)
            }
            _ => None,
        }
    }

    /// The concrete element returned by an erased Iterator.next implementation.
    pub fn iterator_next_arg(&self, key: &MethodKey) -> Option<&Arg> {
        if key.2 != NEXT {
            return None;
        }
        match key.1.as_str() {
            "next" => self.iterator_elements.get(&key.0),
            "previous" => self.list_iterator_elements.get(&key.0),
            _ => None,
        }
    }

    pub fn iterator_may_suspend(&self, owner: &str) -> bool {
        self.suspending_cursors.contains(owner)
    }

    pub fn factory_cursor_may_suspend(&self, owner: &str) -> bool {
        self.suspending_factory_cursors.contains(owner)
    }

    /// The value returned by a checked overriding List.set bridge.
    pub fn checked_list_set_return(&self, key: &MethodKey) -> Option<&Arg> {
        if key.1 == "set"
            && key.2 == list_bridges::SET
            && self
                .supers
                .get(&key.0)
                .is_some_and(|s| s == list_bridges::ARRAY_LIST)
        {
            self.list_declarations.get(&key.0)
        } else {
            None
        }
    }

    pub fn queue_element_array_return(&self, key: &MethodKey) -> bool {
        key.1 == "toArray" && key.2 == queues::TO_ARRAY && self.queue_contracts.contains(&key.0)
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

    fn is_from_view(&self, k: &MethodKey, e: &IrExpr, valid: &HashSet<Loc>) -> bool {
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
                self.is_from_view(k, receiver, valid)
            }
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => self.is_from_view(k, then_expr, valid) && self.is_from_view(k, else_expr, valid),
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
                    && self.is_from_view(&k, v, valid)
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
                .all(|(k, v)| cursor.is_from_view(k, v, &old))
        });
        if valid.len() == before {
            break;
        }
    }
    returns(next).next().is_some() && cursor.checked_returns(next, &valid)
}

/// The concrete view and parameter accepting its owner in `new View(this)`.
pub(super) fn view_constructor<'a>(owner: &str, value: &'a IrExpr) -> Option<(&'a str, Loc)> {
    let IrExpr::NewObject {
        class,
        ctor_desc,
        args,
    } = value
    else {
        return None;
    };
    if !matches!(args.as_slice(), [IrExpr::This(c)] if c == owner)
        || ctor_desc != &format!("(L{owner};)V")
    {
        return None;
    }
    let param = Loc::Local(
        (class.clone(), "<init>".into(), ctor_desc.clone()),
        LocalVar {
            slot: 1,
            bucket: TypeBucket::Ref,
        },
    );
    Some((class, param))
}

fn constructs_view(g: &Generics, owner: &str, value: &IrExpr) -> bool {
    view_constructor(owner, value).is_some_and(|(view, param)| {
        g.iterator_views.contains(view)
            && g.bound.get(view) == g.bound.get(owner)
            && g.args.get(&param) == Some(&Arg::Var)
    })
}

/// Returning a field preserves T only when every store initializes that field with
/// a checked view of the same collection. A caller-supplied cursor can yield anything.
pub(super) fn owned_view_fields(
    views: &HashSet<String>,
    methods: &[Vec<IrMethod>],
) -> HashSet<MemberRef> {
    let mut fields = HashMap::new();
    for m in methods.iter().flatten() {
        for stmt in m.blocks.iter().flat_map(|b| &b.stmts) {
            let IrStmt::PutField {
                field,
                receiver,
                value,
            } = stmt
            else {
                continue;
            };
            let Some(class) = field
                .descriptor
                .strip_prefix('L')
                .and_then(|s| s.strip_suffix(';'))
            else {
                continue;
            };
            if !views.contains(class) {
                continue;
            }
            let own = matches!(receiver, IrExpr::This(c) if c == &field.owner)
                && m.class_name == field.owner
                && m.method_name == "<init>"
                && view_constructor(&field.owner, value).is_some_and(|(view, _)| view == class);
            *fields.entry(field.clone()).or_insert(true) &= own;
        }
    }
    fields
        .into_iter()
        .filter_map(|(field, own)| own.then_some(field))
        .collect()
}

pub(super) fn infer(
    g: &mut Generics,
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    views: &HashMap<String, String>,
    async_methods: &BTreeSet<MethodKey>,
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
    let mut resets = HashSet::new();
    let mut protocol_owners = HashSet::new();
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
            if g.owned_iterator_fields.iter().any(|f| {
                f.descriptor
                    .strip_prefix('L')
                    .and_then(|s| s.strip_suffix(';'))
                    == Some(c.this_class.as_str())
            }) && let Some(has_next) = ms
                .iter()
                .find(|m| !m.is_static && m.method_name == "hasNext" && m.descriptor == "()Z")
                && buckets::nonblocking(c, has_next, async_methods)
                && buckets::nonblocking(c, next, async_methods)
            {
                for reset in ms.iter().filter(|m| {
                    !m.is_static && m.descriptor == "()V" && !m.method_name.starts_with('<')
                }) {
                    if buckets::nonblocking(c, reset, async_methods)
                        && buckets::guarded_reset(reset, has_next, next, layout)
                        && buckets::confined_storage(g, &c.this_class, layout, methods)
                    {
                        resets.insert(key(reset));
                        protocol_owners.insert(c.this_class.as_str());
                        protocol_owners.extend(layout.heads.iter().map(|f| f.owner.as_str()));
                        g.iterator_protocol_fields
                            .extend(layout.links.iter().cloned());
                    }
                }
            }
        }
    }
    for cf in classes
        .iter()
        .filter(|c| protocol_owners.contains(c.this_class.as_str()))
    {
        g.iterator_protocol_fields.extend(
            cf.fields
                .iter()
                .filter(|f| !f.access_flags.is_static())
                .map(|f| MemberRef {
                    owner: cf.this_class.clone(),
                    name: f.name.clone(),
                    descriptor: f.descriptor.clone(),
                    is_interface: false,
                }),
        );
    }
    for (c, ms) in classes.iter().zip(methods) {
        if !g.bound.contains_key(&c.this_class) {
            continue;
        }
        for m in ms
            .iter()
            .filter(|m| !m.is_static && m.method_name == "iterator" && m.descriptor == FACTORY)
        {
            let mut shared = false;
            if returns(m).next().is_some() && returns(m).all(|v| {
                if let IrExpr::GetField {
                    field, receiver, ..
                } = v
                {
                    shared = true;
                    matches!(&**receiver, IrExpr::This(owner) if owner == &c.this_class)
                        && g.owned_iterator_fields.contains(field)
                        && matches!(v.ty(), IrType::Ref(view) if g.iterator_views.contains(&view))
                        && g.expr_arg(&key(m), v, &HashMap::new()) == Some(&Arg::Var)
                } else {
                    constructs_view(g, &c.this_class, v)
                }
            }) {
                let k = key(m);
                g.args.insert(Loc::Return(k.clone()), Arg::Var);
                g.parametric_returns.insert(k);
                g.iterator_factories.insert(c.this_class.clone(), Arg::Var);
                if shared {
                    g.shared_iterator_factories.insert(c.this_class.clone());
                    if buckets::nonblocking(c, m, async_methods)
                        && buckets::factory_resets(m, &resets)
                    {
                        g.reset_iterator_factories.insert(c.this_class.clone());
                    }
                }
            }
        }
    }
    g.elem_returns
        .insert((ITERATOR.into(), "next".into(), NEXT.into()));
    for m in methods.iter().flatten() {
        infer_locals(g, m, async_methods);
    }
}

/// A wrapper can have a fixed element type even when its backing collection is generic.
/// Follow iterator() calls once the backing collections are typed, propagating whether the cursor is shared.
pub(super) fn infer_delegates(
    g: &mut Generics,
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    async_methods: &BTreeSet<MethodKey>,
) {
    let hierarchy = concrete::Hierarchy::new(classes);
    hierarchy.infer_next(g, classes, methods);
    // An implementor's own or inherited class method can replace an interface default.
    // The default body alone cannot constrain invokeinterface's result.
    let mut pending: Vec<_> = classes
        .iter()
        .zip(methods)
        .filter(|(cf, _)| !cf.access_flags.is_interface())
        .flat_map(|(_, ms)| ms)
        .filter(|m| !m.is_static && m.method_name == "iterator" && m.descriptor == FACTORY)
        .collect();
    // A call on a base class can dispatch to an override that returns a different element
    // or a cached iterator. Leave those factories at their erased type.
    let mut overridden = HashSet::new();
    for m in &pending {
        let mut parent = g.supers.get(&m.class_name);
        while let Some(p) = parent {
            if !overridden.insert(p.clone()) {
                break;
            }
            parent = g.supers.get(p);
        }
    }
    pending.retain(|m| {
        !overridden.contains(&m.class_name) && !g.iterator_factories.contains_key(&m.class_name)
    });
    let previous_count = g.iterator_factories.len();
    let temps = HashMap::new();
    loop {
        let before = pending.len();
        pending.retain(|m| {
            let k = key(m);
            let Some(values) = concrete::sources(m) else {
                return true;
            };
            let mut values = values.into_iter().filter(|v| !empty_iterator(v));
            let Some((arg, mut shared)) =
                values.next().and_then(|e| forwarded_arg(g, &k, e, &temps))
            else {
                return true;
            };
            if (arg == Arg::Var && !g.bound.contains_key(&m.class_name))
                || !values.all(|e| {
                    let Some((other, also_shared)) = forwarded_arg(g, &k, e, &temps) else {
                        return false;
                    };
                    shared |= also_shared;
                    arg == other
                })
            {
                return true;
            }
            if arg == Arg::Var {
                g.parametric_returns.insert(k.clone());
            }
            g.args.insert(Loc::Return(k), arg.clone());
            g.iterator_factories.insert(m.class_name.clone(), arg);
            if shared {
                g.shared_iterator_factories.insert(m.class_name.clone());
            }
            false
        });
        if before == pending.len() {
            break;
        }
    }
    hierarchy.inherit_factories(g);
    hierarchy.infer_list_declarations(g, classes, methods);
    hierarchy.infer_aliases(g);
    hierarchy.infer_suspension(g, classes, methods, async_methods);
    // The existing generic container pass already returns T from these Object-bound cursors.
    // Preserve the static factory signature without treating that fact as a runtime proof.
    for m in methods
        .iter()
        .flatten()
        .filter(|m| !m.is_static && m.method_name == "iterator" && m.descriptor == FACTORY)
    {
        if g.bound.contains_key(&m.class_name)
            && !overridden.contains(&m.class_name)
            && returns(m).next().is_some()
            && returns(m).all(|e| {
                view_constructor(&m.class_name, e).is_some_and(|(view, param)| {
                    g.iterator_parameter_contracts.contains(view)
                        && g.arg(&param) == Some(&Arg::Var)
                })
            })
        {
            let k = key(m);
            g.args.insert(Loc::Return(k.clone()), Arg::Var);
            g.parametric_returns.insert(k);
        }
    }
    queues::infer(g, classes, methods);
    if g.iterator_factories.len() != previous_count {
        g.elem_returns
            .insert((ITERATOR.into(), "next".into(), NEXT.into()));
        for m in methods.iter().flatten() {
            infer_locals(g, m, async_methods);
        }
    }
}

fn empty_iterator(value: &IrExpr) -> bool {
    matches!(value, IrExpr::Invoke { method, receiver: Some(r), .. }
        if method.name == "iterator" && method.descriptor == FACTORY && super::collections::is_view(method)
        && matches!(r.as_ref(), IrExpr::Invoke { method, receiver: None, .. }
            if method.owner == "java/util/Collections"
                && matches!((method.name.as_str(), method.descriptor.as_str()),
                    ("emptyList", "()Ljava/util/List;") | ("emptySet", "()Ljava/util/Set;"))))
}

fn forwarded_arg(
    g: &Generics,
    k: &MethodKey,
    value: &IrExpr,
    temps: &HashMap<u32, Arg>,
) -> Option<(Arg, bool)> {
    match value {
        IrExpr::NewObject { class, .. } => Some((
            g.array_iterator_constructor_arg(value)
                .or_else(|| g.iterator_elements.get(class).cloned())?,
            false,
        )),
        IrExpr::Invoke {
            method,
            receiver: Some(_),
            ..
        } if method.name == "iterator" && method.descriptor == FACTORY => {
            if g.iterator_factories.contains_key(&method.owner) {
                Some((
                    g.iterator_arg(k, value, temps)?.clone(),
                    g.shared_iterator_factories.contains(&method.owner),
                ))
            } else if super::collections::is_view(method) {
                Some((g.jdk_collection_arg(k, value)?.clone(), false))
            } else {
                None
            }
        }
        _ if matches!(value.ty(), IrType::Ref(c) if g.iterator_elements.contains_key(&c)) => {
            let IrType::Ref(c) = value.ty() else {
                return None;
            };
            Some((g.iterator_elements[&c].clone(), true))
        }
        _ => None,
    }
}

/// An erased iterator local takes an argument only when all its incoming values agree.
pub(super) fn infer_locals(g: &mut Generics, m: &IrMethod, async_methods: &BTreeSet<MethodKey>) {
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
    let mut reset = HashSet::new();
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
                    && g.iterator_factories.contains_key(&method.owner)
                    && !g.shared_iterator_factories.contains(&method.owner))
            }) {
                fresh.insert(loc.clone());
            } else if values.iter().all(|v| is_reset_factory(g, v)) && !async_methods.contains(&k) {
                // A suspension in the caller could allow another fiber to reuse this cursor.
                reset.insert(loc.clone());
            }
            false
        });
        if defs.len() == before {
            break;
        }
    }
    for (place, values) in defs {
        if !matches!(place, Loc::Local(..)) || values.len() < 2 {
            continue;
        }
        let mut types = Vec::new();
        let all_known = values.iter().all(|value| {
            let Some(ty) = g.iterator_arg(&k, value, &temps).and_then(Arg::ir_type) else {
                return false;
            };
            if !types.contains(&ty) {
                types.push(ty);
            }
            true
        });
        if all_known && types.len() > 1 {
            g.iterator_local_unions.insert(place, types);
        }
    }
    if !fresh.is_empty() || !reset.is_empty() {
        find_guarded_reads(g, m, &k, &fresh, &reset);
    }
}

fn is_reset_factory(g: &Generics, e: &IrExpr) -> bool {
    matches!(e, IrExpr::Invoke { method, .. } if method.name == "iterator"
        && method.descriptor == FACTORY && g.reset_iterator_factories.contains(&method.owner))
}

fn assigned_value<'a>(loc: &Loc, stmt: &'a IrStmt) -> Option<&'a IrExpr> {
    match (loc, stmt) {
        (Loc::Local(_, var), IrStmt::AssignLocal { dst, value }) if var == dst => Some(value),
        (Loc::Temp(_, var), IrStmt::AssignTemp { id, value, .. }) if var == id => Some(value),
        (Loc::Stack(_, var), IrStmt::AssignStackReg { reg, value, .. }) if var == reg => {
            Some(value)
        }
        _ => None,
    }
}

/// An unguarded next through any alias can leave a bucket cursor pointing at an
/// earlier bucket's sentinel. Even a later hasNext can then give a false positive.
/// A certified reset starts a new traversal. Follow it through every incoming
/// path, including loop backedges; calls, suspension and writes to the cursor,
/// bucket array or node links invalidate it until the next reset.
fn shared_read_blocks(
    g: &Generics,
    m: &IrMethod,
    k: &MethodKey,
    loc: &Loc,
    blocks: &HashMap<u32, &IrBlock>,
    guards: &HashMap<u32, Loc>,
) -> HashSet<u32> {
    let entry = m.blocks[0].id;
    let mut incoming = HashMap::from([(entry, false)]);
    let mut pending = vec![entry];
    let mut safe_reads = HashSet::new();
    while let Some(id) = pending.pop() {
        let block = blocks[&id];
        let mut clean = incoming[&id];
        let mut safe_read = false;
        for stmt in &block.stmts {
            if let Some(value) = assigned_value(loc, stmt) {
                clean = is_reset_factory(g, value);
                continue;
            }
            if clean {
                clean = match stmt {
                    IrStmt::AssignLocal { .. }
                    | IrStmt::AssignTemp { .. }
                    | IrStmt::AssignStackReg { .. }
                    | IrStmt::Expr(_) => true,
                    IrStmt::PutField { field, .. } => !g.is_iterator_protocol_field(field),
                    _ => false,
                };
            }
            if clean {
                let (preserved, read) = check_cursor_exprs(k, loc, crate::fields::stmt_exprs(stmt));
                clean = preserved;
                safe_read |= clean && read;
            }
        }
        if clean {
            let (preserved, read) =
                check_cursor_exprs(k, loc, crate::fields::term_exprs(&block.terminator));
            clean = preserved;
            safe_read |= clean && read;
        }
        if guards.get(&id) == Some(loc) {
            if safe_read {
                safe_reads.insert(id);
            } else {
                safe_reads.remove(&id);
            }
        }
        let normal = block
            .terminator
            .successors()
            .into_iter()
            .map(|id| (id, clean));
        let exceptions = block
            .exception_edges
            .iter()
            .map(|e| (e.handler_block, false));
        for (succ, state) in normal.chain(exceptions) {
            if let Some(known) = incoming.get_mut(&succ) {
                if *known && !state {
                    *known = false;
                    pending.push(succ);
                }
            } else {
                incoming.insert(succ, state);
                pending.push(succ);
            }
        }
    }
    safe_reads
}

impl Generics {
    fn is_iterator_protocol_field(&self, field: &MemberRef) -> bool {
        if self.iterator_protocol_fields.contains(field) {
            return true;
        }
        let (owner, _, _) = self.resolve_field(&field.owner, &field.name, &field.descriptor);
        owner != field.owner
            && self.iterator_protocol_fields.contains(&MemberRef {
                owner,
                ..field.clone()
            })
    }
}

/// Inspect all operands of a statement together. Even a sibling operand can
/// invoke user code before next(), depending on JVM evaluation order.
fn check_cursor_exprs(k: &MethodKey, loc: &Loc, roots: Vec<&IrExpr>) -> (bool, bool) {
    let mut preserved = true;
    let mut read = false;
    for root in roots {
        lazarus_ir::temps::visit_exprs_pub(root, &mut |e| match e {
            IrExpr::Invoke {
                method,
                receiver: Some(r),
                ..
            } if method.owner == ITERATOR && location(k, r).as_ref() == Some(loc) => {
                if method.name == "next" && method.descriptor == NEXT {
                    read = true;
                } else if method.name != "hasNext" || method.descriptor != "()Z" {
                    preserved = false;
                }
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
            | IrExpr::BinOp { .. }
            | IrExpr::UnOp { .. }
            | IrExpr::ArrayLoad { .. }
            | IrExpr::ArrayLength(_)
            | IrExpr::GetField { .. }
            | IrExpr::CheckCast { .. }
            | IrExpr::InstanceOf { .. }
            | IrExpr::PostIncLocal { .. } => {}
            _ => preserved = false,
        });
    }
    (preserved, read)
}

/// Some bucket iterators can expose a dummy node if next is called repeatedly past the end.
/// Every use must be a hasNext test or its single guarded read. A shared cursor
/// additionally needs a traversal uninterrupted by possible alias use.
fn find_guarded_reads(
    g: &mut Generics,
    m: &IrMethod,
    k: &MethodKey,
    fresh: &HashSet<Loc>,
    reset: &HashSet<Loc>,
) {
    let mut predecessors = HashMap::<u32, usize>::new();
    let mut guards = HashMap::new();
    let mut uses = HashMap::<Loc, usize>::new();
    let mut allowed = HashMap::<Loc, usize>::new();
    let candidate = |l: &Loc| fresh.contains(l) || reset.contains(l);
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
            && let Some(l) = location(k, r).filter(&candidate)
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
    let mut shared_reads = HashSet::new();
    if !reset.is_empty() {
        let blocks = m.blocks.iter().map(|b| (b.id, b)).collect();
        for loc in reset {
            if guards.values().any(|guard| guard == loc) {
                shared_reads.extend(shared_read_blocks(g, m, k, loc, &blocks, &guards));
            }
        }
    }
    for b in &m.blocks {
        let guard = guards.get(&b.id).filter(|l| {
            predecessors.get(&b.id) == Some(&1)
                && (fresh.contains(*l) || shared_reads.contains(&b.id))
                && !b.stmts.iter().any(|s| assigned_value(l, s).is_some())
        });
        let mut reads = 0;
        for root in b
            .stmts
            .iter()
            .flat_map(crate::fields::stmt_exprs)
            .chain(crate::fields::term_exprs(&b.terminator))
        {
            lazarus_ir::temps::visit_exprs_pub(root, &mut |e| {
                if let Some(l) = location(k, e).filter(&candidate) {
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
