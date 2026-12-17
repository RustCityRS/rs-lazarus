//! The class model, a walker over structured IR, and what the roots reach.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use lazarus_cfg::StructuredStmt;
use lazarus_ir::{InvokeKind, IrCondition, IrExpr, IrStmt, IrTerminator};

use crate::dump::{Class, Field, Method};

pub type MKey = (String, String, String);

pub fn key(c: &str, n: &str, d: &str) -> MKey {
    (c.to_owned(), n.to_owned(), d.to_owned())
}

pub struct Prog<'a> {
    pub classes: BTreeMap<&'a str, &'a Class>,
}

impl<'a> Prog<'a> {
    pub fn new(classes: &'a [Class]) -> Self {
        Self {
            classes: classes.iter().map(|c| (c.name.as_str(), c)).collect(),
        }
    }

    pub fn class(&self, name: &str) -> Option<&'a Class> {
        self.classes.get(name).copied()
    }

    /// A class with a struct type: internal and not an interface.
    pub fn is_object_class(&self, name: &str) -> bool {
        self.class(name).is_some_and(|c| !c.is_interface())
    }

    pub fn super_of(&self, name: &str) -> Option<&'a str> {
        let sup = self.class(name)?.super_class.as_deref()?;
        self.classes.get_key_value(sup).map(|(k, _)| *k)
    }

    /// The class and its internal ancestors, nearest first.
    pub fn ancestors(&self, name: &str) -> Vec<&'a str> {
        let mut out = Vec::new();
        let mut cur = self.classes.get_key_value(name).map(|(k, _)| *k);
        while let Some(c) = cur {
            out.push(c);
            cur = self.super_of(c);
        }
        out
    }

    pub fn is_subclass(&self, sub: &str, sup: &str) -> bool {
        self.ancestors(sub).contains(&sup)
    }

    /// Every internal class below `name` (not `name` itself).
    pub fn subclasses(&self, name: &str) -> Vec<&'a str> {
        self.classes
            .keys()
            .copied()
            .filter(|c| *c != name && self.is_subclass(c, name))
            .collect()
    }

    pub fn has_subclasses(&self, name: &str) -> bool {
        self.classes
            .values()
            .any(|c| c.super_class.as_deref() == Some(name))
    }

    pub fn method(&self, class: &str, name: &str, desc: &str) -> Option<&'a Method> {
        self.class(class)?
            .methods
            .iter()
            .find(|m| m.name == name && m.descriptor == desc)
    }

    /// JVM method resolution: the class, then its superclasses.
    pub fn resolve_method(
        &self,
        class: &str,
        name: &str,
        desc: &str,
    ) -> Option<(&'a str, &'a Method)> {
        for c in self.ancestors(class) {
            if let Some(m) = self.method(c, name, desc) {
                return Some((c, m));
            }
        }
        None
    }

    /// JVM field resolution: the class, its interfaces (constants), then its superclasses.
    pub fn resolve_field(
        &self,
        class: &str,
        name: &str,
        desc: &str,
    ) -> Option<(&'a str, &'a Field)> {
        for c in self.ancestors(class) {
            let cls = self.class(c)?;
            if let Some(f) = cls
                .fields
                .iter()
                .find(|f| f.name == name && f.descriptor == desc)
            {
                return Some((c, f));
            }
            for i in &cls.interfaces {
                if let Some((ic, f)) = self.resolve_field(i, name, desc) {
                    return Some((ic, f));
                }
            }
        }
        None
    }

    /// Whether `class` implements `iface`, through its ancestors and their superinterfaces.
    pub fn implements(&self, class: &str, iface: &str) -> bool {
        let mut stack: Vec<&str> = Vec::new();
        for c in self.ancestors(class) {
            if let Some(cls) = self.class(c) {
                stack.extend(cls.interfaces.iter().map(String::as_str));
            }
        }
        let mut seen = BTreeSet::new();
        while let Some(i) = stack.pop() {
            if i == iface {
                return true;
            }
            if seen.insert(i.to_owned())
                && let Some(cls) = self.class(i)
            {
                stack.extend(cls.interfaces.iter().map(String::as_str));
            }
        }
        false
    }

    /// The topmost class that declares this overridable method: its vtable slot is named after it.
    pub fn slot_root(&self, class: &str, name: &str, desc: &str) -> &'a str {
        let mut root = None;
        for c in self.ancestors(class) {
            if self.method(c, name, desc).is_some_and(Method::is_virtual) {
                root = Some(c);
            }
        }
        root.unwrap_or_else(|| self.classes.get_key_value(class).map(|(k, _)| *k).unwrap())
    }

    /// The class whose struct type `this` has in a method of `class`.
    pub fn this_class(&self, class: &str, m: &Method) -> &'a str {
        if m.is_virtual() {
            self.slot_root(class, &m.name, &m.descriptor)
        } else {
            self.classes.get_key_value(class).map(|(k, _)| *k).unwrap()
        }
    }

    /// The topmost classes implementing `iface`: those whose superclass does not. Disjoint
    /// hierarchies, so an object is an instance of at most one.
    pub fn iface_roots(&self, iface: &str) -> Vec<&'a str> {
        self.classes
            .keys()
            .copied()
            .filter(|c| self.is_object_class(c) && self.implements(c, iface))
            .filter(|c| self.super_of(c).is_none_or(|s| !self.implements(s, iface)))
            .collect()
    }

    /// How an interface call dispatches: per class (disjoint hierarchies), a class that has the
    /// method (declared or inherited, so its vtable can carry it) and the implementations below it.
    /// A root without the method is split into its subclasses.
    pub fn iface_targets(&self, iface: &str, name: &str, desc: &str) -> Vec<(&'a str, Vec<MKey>)> {
        let mut out = Vec::new();
        let mut stack: Vec<&'a str> = self.iface_roots(iface);
        while let Some(c) = stack.pop() {
            if self
                .resolve_method(c, name, desc)
                .is_some_and(|(_, m)| m.is_virtual())
            {
                let impls = self.implementations(InvokeKind::Virtual, c, name, desc);
                if !impls.is_empty() {
                    out.push((c, impls));
                }
            } else {
                stack.extend(
                    self.classes
                        .iter()
                        .filter(|(_, cls)| cls.super_class.as_deref() == Some(c))
                        .map(|(k, _)| *k),
                );
            }
        }
        out.sort();
        out
    }

    /// The methods a call can run: one per concrete class it can dispatch to.
    pub fn implementations(
        &self,
        kind: InvokeKind,
        owner: &str,
        name: &str,
        desc: &str,
    ) -> Vec<MKey> {
        let mut out: Vec<MKey> = Vec::new();
        for c in self.candidates(kind, owner) {
            let Some(cls) = self.class(c) else { continue };
            if cls.is_abstract() {
                continue;
            }
            if let Some((dc, m)) = self.resolve_method(c, name, desc)
                && m.body.is_some()
            {
                let k = key(dc, name, desc);
                if !out.contains(&k) {
                    out.push(k);
                }
            }
        }
        out
    }

    /// Whether a client object a virtual or interface call on `owner` could run on can exist:
    /// some class at or under `owner` (or implementing it) is not abstract. When none is, every
    /// such call has a null receiver.
    pub fn instantiable(&self, kind: InvokeKind, owner: &str) -> bool {
        self.candidates(kind, owner)
            .into_iter()
            .any(|c| self.class(c).is_some_and(|cls| !cls.is_abstract()))
    }

    fn candidates(&self, kind: InvokeKind, owner: &str) -> Vec<&str> {
        match kind {
            InvokeKind::Interface => self
                .classes
                .keys()
                .copied()
                .filter(|c| self.implements(c, owner))
                .collect(),
            _ => std::iter::once(owner)
                .chain(self.subclasses(owner))
                .filter_map(|c| self.classes.get_key_value(c).map(|(k, _)| *k))
                .collect(),
        }
    }
}

/// One expression or statement met by [`walk`].
pub enum Node<'b> {
    Expr(&'b IrExpr),
    Stmt(&'b IrStmt),
}

pub fn walk<'b>(stmts: &'b [StructuredStmt], f: &mut dyn FnMut(Node<'b>)) {
    for s in stmts {
        walk_structured(s, f);
    }
}

fn walk_structured<'b>(s: &'b StructuredStmt, f: &mut dyn FnMut(Node<'b>)) {
    match s {
        StructuredStmt::Ir(st) => walk_stmt(st, f),
        StructuredStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            walk_cond(cond, f);
            walk(then_body, f);
            walk(else_body, f);
        }
        StructuredStmt::While { cond, body } | StructuredStmt::DoWhile { body, cond } => {
            walk_cond(cond, f);
            walk(body, f);
        }
        StructuredStmt::For {
            init,
            cond,
            step,
            body,
        } => {
            if let Some(i) = init {
                walk_stmt(i, f);
            }
            walk_cond(cond, f);
            if let Some(s) = step {
                walk_stmt(s, f);
            }
            walk(body, f);
        }
        StructuredStmt::Loop { body } | StructuredStmt::Block(body) => walk(body, f),
        StructuredStmt::Switch {
            expr,
            cases,
            default,
        } => {
            walk_expr(expr, f);
            for (_, b) in cases {
                walk(b, f);
            }
            walk(default, f);
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            walk(try_body, f);
            for c in catches {
                walk(&c.body, f);
            }
        }
        StructuredStmt::Labeled { body, .. } => walk_structured(body, f),
        StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => walk_expr(e, f),
        StructuredStmt::ReturnBool(c) => walk_cond(c, f),
        StructuredStmt::Dispatch { cases, .. } => {
            for c in cases {
                for st in &c.stmts {
                    walk_stmt(st, f);
                }
                match &c.terminator {
                    IrTerminator::CondBranch { cond, .. } => walk_cond(cond, f),
                    IrTerminator::Switch { expr, .. } | IrTerminator::Throw(expr) => {
                        walk_expr(expr, f)
                    }
                    IrTerminator::Return(Some(e)) => walk_expr(e, f),
                    _ => {}
                }
            }
        }
        StructuredStmt::Return(None)
        | StructuredStmt::Break
        | StructuredStmt::BreakLabel(_)
        | StructuredStmt::Continue
        | StructuredStmt::ContinueLabel(_) => {}
    }
}

pub fn walk_stmt<'b>(s: &'b IrStmt, f: &mut dyn FnMut(Node<'b>)) {
    f(Node::Stmt(s));
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. } => walk_expr(value, f),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            walk_expr(array, f);
            walk_expr(index, f);
            walk_expr(value, f);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            walk_expr(receiver, f);
            walk_expr(value, f);
        }
        IrStmt::Expr(e) | IrStmt::MonitorEnter(e) | IrStmt::MonitorExit(e) => walk_expr(e, f),
    }
}

pub fn walk_cond<'b>(c: &'b IrCondition, f: &mut dyn FnMut(Node<'b>)) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            walk_expr(lhs, f);
            walk_expr(rhs, f);
        }
        IrCondition::IsNull { expr, .. } => walk_expr(expr, f),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            walk_cond(a, f);
            walk_cond(b, f);
        }
    }
}

pub fn walk_expr<'b>(e: &'b IrExpr, f: &mut dyn FnMut(Node<'b>)) {
    f(Node::Expr(e));
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            walk_expr(lhs, f);
            walk_expr(rhs, f);
        }
        IrExpr::UnOp { operand, .. } => walk_expr(operand, f),
        IrExpr::ArrayLoad { array, index, .. } => {
            walk_expr(array, f);
            walk_expr(index, f);
        }
        IrExpr::ArrayLength(a) => walk_expr(a, f),
        IrExpr::GetField { receiver, .. } | IrExpr::PostIncField { receiver, .. } => {
            walk_expr(receiver, f)
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                walk_expr(r, f);
            }
            for a in args {
                walk_expr(a, f);
            }
        }
        IrExpr::NewExternal { args, .. } | IrExpr::NewObject { args, .. } => {
            for a in args {
                walk_expr(a, f);
            }
        }
        IrExpr::NewArray { length, .. } => walk_expr(length, f),
        IrExpr::ArrayInit { elements, .. } => {
            for a in elements {
                walk_expr(a, f);
            }
        }
        IrExpr::MultiANewArray { dims, .. } => {
            for a in dims {
                walk_expr(a, f);
            }
        }
        IrExpr::CheckCast { expr, .. } | IrExpr::InstanceOf { expr, .. } => walk_expr(expr, f),
        IrExpr::StringConcat(parts) => {
            for a in parts {
                walk_expr(a, f);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            walk_cond(cond, f);
            walk_expr(then_expr, f);
            walk_expr(else_expr, f);
        }
        _ => {}
    }
}

#[derive(Default)]
pub struct Reach {
    /// Methods with bodies that will be compiled.
    pub methods: BTreeSet<MKey>,
    /// Classes whose static initializer runs (with a `<clinit>` body or not).
    pub initialized: BTreeSet<String>,
    /// `(slot root, name, descriptor)` of calls that need a vtable.
    pub vslots: BTreeSet<MKey>,
    /// Classes touched by each reached method: what its static initializer needs first.
    pub touches: BTreeMap<MKey, BTreeSet<String>>,
    /// Calls from each reached method, for the initializer order.
    pub calls: BTreeMap<MKey, BTreeSet<MKey>>,
}

/// Every method with a body, from every class (a whole client: the runtime can call anything).
pub fn reach_all(prog: &Prog) -> Reach {
    let mut start: Vec<MKey> = Vec::new();
    for (c, cls) in &prog.classes {
        for m in &cls.methods {
            if m.body.is_some() {
                start.push(key(c, &m.name, &m.descriptor));
            }
        }
    }
    reach_methods(prog, start)
}

/// What the static methods (and static initializers) of the root classes reach.
pub fn reach(prog: &Prog, roots: &[String]) -> Reach {
    let mut start: Vec<MKey> = Vec::new();
    for root in roots {
        let Some(cls) = prog.class(root) else {
            panic!("root class {root} is not in the dump");
        };
        for m in &cls.methods {
            if m.is_static() && m.body.is_some() {
                start.push(key(root, &m.name, &m.descriptor));
            }
        }
    }
    let mut r = reach_methods(prog, start);
    for root in roots {
        for c in prog.ancestors(root) {
            r.initialized.insert(c.to_owned());
        }
    }
    r
}

fn reach_methods(prog: &Prog, start: Vec<MKey>) -> Reach {
    let mut r = Reach::default();
    let mut queue: VecDeque<MKey> = VecDeque::new();

    fn add(r: &mut Reach, q: &mut VecDeque<MKey>, k: MKey) {
        if r.methods.insert(k.clone()) {
            q.push_back(k);
        }
    }
    fn init(prog: &Prog, r: &mut Reach, q: &mut VecDeque<MKey>, class: &str) {
        for c in prog.ancestors(class) {
            if r.initialized.insert(c.to_owned())
                && prog
                    .method(c, "<clinit>", "()V")
                    .is_some_and(|m| m.body.is_some())
            {
                add(r, q, key(c, "<clinit>", "()V"));
            }
        }
    }

    for k in start {
        let class = k.0.clone();
        add(&mut r, &mut queue, k);
        if prog.method(&class, "<clinit>", "()V").is_some() {
            init(prog, &mut r, &mut queue, &class);
        }
    }

    while let Some(k) = queue.pop_front() {
        let m = prog
            .method(&k.0, &k.1, &k.2)
            .expect("reached method exists");
        let Some(body) = &m.body else { continue };
        let mut touched: BTreeSet<String> = BTreeSet::new();
        let mut calls: BTreeSet<MKey> = BTreeSet::new();
        let mut new_methods: Vec<MKey> = Vec::new();
        let mut new_inits: Vec<String> = Vec::new();
        walk(body, &mut |n| match n {
            Node::Expr(IrExpr::Invoke { kind, method, .. }) => {
                if prog.class(&method.owner).is_none() {
                    return;
                }
                match kind {
                    InvokeKind::Static | InvokeKind::Special => {
                        if let Some((dc, _)) =
                            prog.resolve_method(&method.owner, &method.name, &method.descriptor)
                        {
                            let mk = key(dc, &method.name, &method.descriptor);
                            calls.insert(mk.clone());
                            new_methods.push(mk);
                            if *kind == InvokeKind::Static {
                                touched.insert(dc.to_owned());
                                new_inits.push(dc.to_owned());
                            }
                        }
                    }
                    InvokeKind::Virtual | InvokeKind::Interface => {
                        let impls = prog.implementations(
                            *kind,
                            &method.owner,
                            &method.name,
                            &method.descriptor,
                        );
                        if impls.len() > 1 && *kind == InvokeKind::Interface {
                            // a type test per implementing hierarchy, then its vtable (codegen icall)
                            for (c, below) in
                                prog.iface_targets(&method.owner, &method.name, &method.descriptor)
                            {
                                if below.len() > 1 {
                                    let root = prog.slot_root(c, &method.name, &method.descriptor);
                                    r.vslots.insert(key(root, &method.name, &method.descriptor));
                                    for i in prog.implementations(
                                        InvokeKind::Virtual,
                                        root,
                                        &method.name,
                                        &method.descriptor,
                                    ) {
                                        calls.insert(i.clone());
                                        new_methods.push(i);
                                    }
                                }
                            }
                        }
                        if impls.len() > 1 && *kind == InvokeKind::Virtual {
                            // every class under the slot's root gets a vtable entry, so all of
                            // their implementations are compiled, not only those under `owner`
                            let root =
                                prog.slot_root(&method.owner, &method.name, &method.descriptor);
                            r.vslots.insert(key(root, &method.name, &method.descriptor));
                            for i in prog.implementations(
                                InvokeKind::Virtual,
                                root,
                                &method.name,
                                &method.descriptor,
                            ) {
                                calls.insert(i.clone());
                                new_methods.push(i);
                            }
                        }
                        for i in impls {
                            calls.insert(i.clone());
                            new_methods.push(i);
                        }
                    }
                }
            }
            Node::Expr(IrExpr::NewObject {
                class, ctor_desc, ..
            }) => {
                if prog.class(class).is_some() {
                    let mk = key(class, "<init>", ctor_desc);
                    calls.insert(mk.clone());
                    new_methods.push(mk);
                    touched.insert(class.clone());
                    new_inits.push(class.clone());
                }
            }
            Node::Expr(IrExpr::Alloc(class)) => {
                if prog.class(class).is_some() {
                    touched.insert(class.clone());
                    new_inits.push(class.clone());
                }
            }
            Node::Expr(IrExpr::GetStatic { field, .. })
            | Node::Expr(IrExpr::PostIncStatic { field, .. })
            | Node::Stmt(IrStmt::PutStatic { field, .. }) => {
                if let Some((dc, _)) =
                    prog.resolve_field(&field.owner, &field.name, &field.descriptor)
                {
                    touched.insert(dc.to_owned());
                    new_inits.push(dc.to_owned());
                }
            }
            _ => {}
        });
        for mk in new_methods {
            if prog
                .method(&mk.0, &mk.1, &mk.2)
                .is_some_and(|m| m.body.is_some())
            {
                add(&mut r, &mut queue, mk);
            }
        }
        for c in new_inits {
            init(prog, &mut r, &mut queue, &c);
        }
        r.touches.insert(k.clone(), touched);
        r.calls.insert(k, calls);
    }
    r
}

/// An order for the static initializers: a class's initializer runs after those of the classes
/// it (or anything it calls) uses, as the JVM's lazy initialization would mostly have it.
pub fn clinit_order(prog: &Prog, r: &Reach) -> Vec<String> {
    let mut deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for c in &r.initialized {
        let mut d: BTreeSet<String> = BTreeSet::new();
        if let Some(sup) = prog.super_of(c) {
            d.insert(sup.to_owned());
        }
        let start = key(c, "<clinit>", "()V");
        if r.methods.contains(&start) {
            let mut seen: BTreeSet<MKey> = BTreeSet::new();
            let mut stack = vec![start];
            while let Some(m) = stack.pop() {
                if !seen.insert(m.clone()) {
                    continue;
                }
                if let Some(t) = r.touches.get(&m) {
                    d.extend(t.iter().cloned());
                }
                if let Some(cs) = r.calls.get(&m) {
                    stack.extend(cs.iter().filter(|k| k.1 != "<clinit>").cloned());
                }
            }
        }
        d.remove(c);
        deps.insert(c.clone(), d);
    }
    let mut order = Vec::new();
    let mut state: BTreeMap<String, u8> = BTreeMap::new();
    fn visit(
        c: &str,
        deps: &BTreeMap<String, BTreeSet<String>>,
        state: &mut BTreeMap<String, u8>,
        order: &mut Vec<String>,
    ) {
        if state.get(c).is_some() {
            return;
        }
        state.insert(c.to_owned(), 1);
        if let Some(ds) = deps.get(c) {
            for d in ds {
                visit(d, deps, state, order);
            }
        }
        state.insert(c.to_owned(), 2);
        order.push(c.to_owned());
    }
    for c in deps.keys() {
        visit(c, &deps, &mut state, &mut order);
    }
    order
}
