//! Element, key and value types recovered from writes to modeled JDK containers.

use super::{
    Analysis, Arg, Fix, Generics, ITERATOR, Loc, MethodKey, OBJECT, Put, Ty, Walk, analyse,
};
use lazarus_classfile::{ClassFile, MemberRef};
use lazarus_ir::{IrExpr, IrMethod, IrType};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) const COLLECTION: &str = "java/util/Collection";
pub(super) const MAP: &str = "java/util/Map";
pub const ENTRY: &str = "java/util/Map$Entry";
const HASH_MAP: &str = "java/util/HashMap";
const HASHTABLE: &str = "java/util/Hashtable";
const SET: &str = "java/util/Set";
const HASH_SET: &str = "java/util/HashSet";
const QUEUE: &str = "java/util/Queue";
const ABSTRACT_QUEUE: &str = "java/util/AbstractQueue";
const CONCURRENT_QUEUE: &str = "java/util/concurrent/ConcurrentLinkedQueue";
const LIST: &str = "java/util/List";
const ABSTRACT_LIST: &str = "java/util/AbstractList";
const ARRAY_LIST: &str = "java/util/ArrayList";
const LINKED_LIST: &str = "java/util/LinkedList";
const VECTOR: &str = "java/util/Vector";
const STACK: &str = "java/util/Stack";
const ENUMERATION: &str = "java/util/Enumeration";
const LIST_ITERATOR: &str = "java/util/ListIterator";
const ITERABLE: &str = "java/lang/Iterable";

pub fn jdk_collection(class: &str) -> Option<&'static str> {
    [
        MAP,
        HASH_MAP,
        HASHTABLE,
        ENTRY,
        COLLECTION,
        SET,
        HASH_SET,
        QUEUE,
        ABSTRACT_QUEUE,
        CONCURRENT_QUEUE,
        LIST,
        ABSTRACT_LIST,
        ARRAY_LIST,
        LINKED_LIST,
        VECTOR,
        STACK,
        ITERABLE,
        ITERATOR,
        LIST_ITERATOR,
        ENUMERATION,
    ]
    .into_iter()
    .find(|&c| class == c)
}

pub fn map_or_entry(c: &str) -> bool {
    matches!(c, MAP | HASH_MAP | HASHTABLE | ENTRY)
}

pub fn jdk_collection_subtype(sub: &str, sup: &str) -> bool {
    match sub {
        HASH_MAP | HASHTABLE => sup == MAP,
        HASH_SET => matches!(sup, SET | COLLECTION | ITERABLE),
        CONCURRENT_QUEUE => matches!(sup, ABSTRACT_QUEUE | QUEUE | COLLECTION | ITERABLE),
        ABSTRACT_QUEUE => matches!(sup, QUEUE | COLLECTION | ITERABLE),
        LINKED_LIST => matches!(sup, QUEUE | ABSTRACT_LIST | LIST | COLLECTION | ITERABLE),
        ARRAY_LIST | VECTOR => matches!(sup, ABSTRACT_LIST | LIST | COLLECTION | ITERABLE),
        STACK => matches!(sup, VECTOR | ABSTRACT_LIST | LIST | COLLECTION | ITERABLE),
        ABSTRACT_LIST => matches!(sup, LIST | COLLECTION | ITERABLE),
        QUEUE | SET | LIST => matches!(sup, COLLECTION | ITERABLE),
        COLLECTION => sup == ITERABLE,
        LIST_ITERATOR => sup == ITERATOR,
        _ => false,
    }
}

pub(super) fn upcast(src: &IrType, target: &IrType) -> bool {
    matches!((src, target), (IrType::Ref(a), IrType::Ref(b)) if a == b || jdk_collection_subtype(a, b))
}

pub(super) fn allocation(class: &str, ctor: &str) -> Option<&'static str> {
    match (class, ctor) {
        (HASH_MAP | HASHTABLE, "()V" | "(I)V") => Some(MAP),
        (ARRAY_LIST | HASH_SET | VECTOR, "()V" | "(I)V")
        | (LINKED_LIST | CONCURRENT_QUEUE | STACK, "()V") => Some(COLLECTION),
        _ => None,
    }
}

pub(super) fn has_allocation(expr: &IrExpr) -> bool {
    let mut found = false;
    lazarus_ir::temps::visit_exprs_pub(expr, &mut |e| {
        if let IrExpr::NewExternal {
            class, ctor_desc, ..
        } = e
        {
            found |= allocation(class, ctor_desc).is_some();
        }
    });
    found
}

/// A map's two independent type arguments, the set returned by entrySet, and the
/// possible entry handed out by an erased Iterator.next.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Slot {
    Key,
    Value,
    Entries,
    Member,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Iterator,
    View(Slot),
    Next,
    Read,
    ReadSlot(Slot),
    Add,
    Push,
    AddAll,
    Put,
    PutAll,
    SetValue,
    Observe,
    Unknown,
}

fn operation(m: &MemberRef) -> Operation {
    let owner = m.owner.as_str();
    let map = matches!(owner, MAP | HASH_MAP | HASHTABLE);
    let vector = matches!(owner, VECTOR | STACK);
    let list = vector || matches!(owner, LIST | ABSTRACT_LIST | ARRAY_LIST | LINKED_LIST);
    let queue = matches!(
        owner,
        QUEUE | ABSTRACT_QUEUE | CONCURRENT_QUEUE | LINKED_LIST
    );
    let collection = list || queue || matches!(owner, COLLECTION | SET | HASH_SET);
    let iterator = matches!(owner, ITERATOR | LIST_ITERATOR);
    match (m.name.as_str(), m.descriptor.as_str()) {
        ("entrySet", "()Ljava/util/Set;") if map => Operation::View(Slot::Entries),
        ("keySet", "()Ljava/util/Set;") if map => Operation::View(Slot::Key),
        ("values", "()Ljava/util/Collection;") if map => Operation::View(Slot::Value),
        ("keys", "()Ljava/util/Enumeration;") if owner == HASHTABLE => Operation::View(Slot::Key),
        ("elements", "()Ljava/util/Enumeration;") if owner == HASHTABLE => {
            Operation::View(Slot::Value)
        }
        ("put", "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;") if map => {
            Operation::Put
        }
        ("putAll", "(Ljava/util/Map;)V") if map => Operation::PutAll,
        ("get" | "remove", "(Ljava/lang/Object;)Ljava/lang/Object;") if map => {
            Operation::ReadSlot(Slot::Value)
        }
        ("getKey", "()Ljava/lang/Object;") if owner == ENTRY => Operation::ReadSlot(Slot::Key),
        ("getValue", "()Ljava/lang/Object;") if owner == ENTRY => Operation::ReadSlot(Slot::Value),
        ("setValue", "(Ljava/lang/Object;)Ljava/lang/Object;") if owner == ENTRY => {
            Operation::SetValue
        }
        ("iterator", "()Ljava/util/Iterator;") if collection || owner == ITERABLE => {
            Operation::Iterator
        }
        ("listIterator", "()Ljava/util/ListIterator;") if list => Operation::Iterator,
        ("elements", "()Ljava/util/Enumeration;") if vector => Operation::Iterator,
        ("next", "()Ljava/lang/Object;") if iterator => Operation::Next,
        ("previous", "()Ljava/lang/Object;") if owner == LIST_ITERATOR => Operation::Next,
        ("nextElement", "()Ljava/lang/Object;") if owner == ENUMERATION => Operation::Read,
        ("get" | "elementAt", "(I)Ljava/lang/Object;") if list => Operation::Read,
        ("poll" | "peek" | "remove", "()Ljava/lang/Object;") if queue => Operation::Read,
        ("pollFirst", "()Ljava/lang/Object;") if owner == LINKED_LIST => Operation::Read,
        ("pop", "()Ljava/lang/Object;") if owner == STACK => Operation::Read,
        ("push", "(Ljava/lang/Object;)Ljava/lang/Object;") if owner == STACK => Operation::Push,
        ("add", "(Ljava/lang/Object;)Z") if collection => Operation::Add,
        ("offer", "(Ljava/lang/Object;)Z") if queue => Operation::Add,
        ("add", "(Ljava/lang/Object;)V") if owner == LIST_ITERATOR => Operation::Add,
        ("addElement", "(Ljava/lang/Object;)V") | ("insertElementAt", "(Ljava/lang/Object;I)V")
            if vector =>
        {
            Operation::Add
        }
        ("addAll", "(Ljava/util/Collection;)Z") if collection => Operation::AddAll,
        ("hasNext", "()Z") | ("remove", "()V") if iterator => Operation::Observe,
        ("hasMoreElements", "()Z") if owner == ENUMERATION => Operation::Observe,
        ("containsKey", "(Ljava/lang/Object;)Z") if map => Operation::Observe,
        ("size", "()I") | ("clear", "()V") | ("isEmpty", "()Z") if map || collection => {
            Operation::Observe
        }
        ("contains" | "remove" | "removeElement", "(Ljava/lang/Object;)Z")
        | ("toArray", "()[Ljava/lang/Object;")
        | ("toArray", "([Ljava/lang/Object;)[Ljava/lang/Object;")
            if collection =>
        {
            Operation::Observe
        }
        _ => Operation::Unknown,
    }
}

impl Operation {
    fn read_slot(self) -> Option<Slot> {
        match self {
            Self::ReadSlot(s) => Some(s),
            Self::Put | Self::SetValue => Some(Slot::Value),
            _ => None,
        }
    }
}

pub(super) fn is_view(m: &MemberRef) -> bool {
    matches!(
        operation(m),
        Operation::Iterator | Operation::View(_) | Operation::Next
    )
}

pub(super) fn entry_cast(e: &IrExpr, target: &IrType) -> bool {
    matches!(target, IrType::Ref(c) if c == ENTRY)
        && matches!(e, IrExpr::Invoke { method, .. } if operation(method) == Operation::Next)
}

impl Arg {
    fn map_part(&self, slot: Slot) -> Option<&Arg> {
        let Self::Map { key, value } = self else {
            return None;
        };
        match slot {
            Slot::Key => key.as_deref(),
            Slot::Value => value.as_deref(),
            _ => None,
        }
    }
}

impl Generics {
    pub(super) fn collection_read_type(&self, key: &MethodKey, e: &IrExpr) -> Option<IrType> {
        let IrExpr::Invoke {
            method,
            receiver: Some(r),
            ..
        } = e
        else {
            return None;
        };
        let op = operation(method);
        if let Some(s) = op.read_slot() {
            return self.jdk_collection_arg(key, r)?.map_part(s)?.ir_type();
        }
        if !matches!(op, Operation::Next | Operation::Read | Operation::Push) {
            return None;
        }
        let arg = self.jdk_collection_arg(key, r)?;
        if op == Operation::Next && matches!(arg, Arg::Map { .. }) {
            return Some(IrType::Ref(ENTRY.into()));
        }
        arg.ir_type()
    }
}

pub(super) fn infer(
    g: &mut Generics,
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    internal: &BTreeSet<String>,
    hoisted: &HashMap<MethodKey, IrExpr>,
) {
    let containers = HashMap::from([
        (COLLECTION.into(), OBJECT.into()),
        (MAP.into(), OBJECT.into()),
    ]);
    let result = analyse(
        g,
        &containers,
        &HashSet::new(),
        classes,
        methods,
        internal,
        Analysis::JdkCollections,
        hoisted,
    );
    g.jdk_collections = result.args;
}

impl Walk<'_> {
    /// The hoister has already removed these stores from <clinit>. Walk their original
    /// expressions so field allocations, aliases and calls have the same meaning here.
    pub(super) fn hoisted_collections(&mut self, hoisted: &HashMap<MethodKey, IrExpr>) {
        let mut init = IrMethod {
            class_name: String::new(),
            method_name: "<clinit>".into(),
            descriptor: "()V".into(),
            is_static: true,
            return_type: lazarus_classfile::ReturnType::Void,
            params: vec![],
            blocks: vec![],
            locals: Default::default(),
            stack_regs: Default::default(),
            slot_names: Default::default(),
            slot_origins: Default::default(),
        };
        for ((owner, name, desc), value) in hoisted {
            init.class_name.clone_from(owner);
            self.cur = Some((
                owner.clone(),
                init.method_name.clone(),
                init.descriptor.clone(),
            ));
            let ty = lazarus_classfile::parse_field_descriptor(desc)
                .ok()
                .map(|ft| IrType::from_field_type(&ft));
            self.assign(
                Loc::Field(owner.clone(), name.clone(), desc.clone()),
                ty.as_ref(),
                value,
                &init,
            );
        }
    }

    fn project(&mut self, owner: usize, slot: Slot) -> usize {
        let key = (self.find_ro(owner), slot);
        if let Some(&n) = self.jdk_slots.get(&key) {
            return n;
        }
        let class = if slot == Slot::Member {
            MAP
        } else {
            COLLECTION
        };
        let n = self.fresh(class.into(), None);
        self.jdk_slots.insert(key, n);
        if matches!(slot, Slot::Key | Slot::Value) {
            self.plain_collections.insert(n);
        }
        if slot == Slot::Entries {
            let t = self.tv_of(n);
            self.tvars[t].puts.push(Put::Class(ENTRY.into()));
            let member = self.project(n, Slot::Member);
            self.unify(owner, member);
        }
        n
    }

    pub(super) fn collection_call(
        &mut self,
        receiver: Option<usize>,
        method: &MemberRef,
        args: &[IrExpr],
        m: &IrMethod,
    ) -> Option<usize> {
        let op = operation(method);
        if let (Some(r), Some(slot)) = (receiver, op.read_slot()) {
            self.project(r, slot);
        }
        for (i, arg) in args.iter().enumerate() {
            let group = self.eval(arg, m);
            if matches!(op, Operation::AddAll | Operation::PutAll)
                && let Some(dest) = receiver
            {
                if matches!(arg, IrExpr::Null) {
                    continue;
                }
                if let Some(source) = group {
                    self.bulk_sources.push((dest, source));
                    if op == Operation::AddAll {
                        // Copies of live entries can later be mutated through the destination.
                        let member = self.project(source, Slot::Member);
                        self.escape(member);
                    }
                }
                if op == Operation::PutAll {
                    for slot in [Slot::Key, Slot::Value] {
                        let to = self.project(dest, slot);
                        let from = group.map(|n| self.project(n, slot));
                        let t = self.tv_of(to);
                        self.tvars[t].puts.push(from.map_or(Put::Top, Put::Elem));
                    }
                } else {
                    let t = self.tv_of(dest);
                    self.tvars[t].puts.push(group.map_or(Put::Top, Put::Elem));
                }
                continue;
            }
            if let Some(n) = group {
                self.escape(n);
            }
            if let Some(r) = receiver
                && !matches!(arg, IrExpr::Null)
            {
                let target = match op {
                    Operation::Add | Operation::Push if i == 0 => r,
                    Operation::Put => self.project(r, if i == 0 { Slot::Key } else { Slot::Value }),
                    Operation::SetValue => self.project(r, Slot::Value),
                    _ => continue,
                };
                let put = self.put(arg, m);
                let t = self.tv_of(target);
                self.tvars[t].puts.push(put);
            }
        }
        let r = receiver?;
        match op {
            Operation::Iterator => Some(r),
            Operation::View(slot) => Some(self.project(r, slot)),
            Operation::Next => Some(self.project(r, Slot::Member)),
            Operation::Unknown => {
                self.escape(r);
                None
            }
            Operation::Observe
                if matches!(
                    method.name.as_str(),
                    "toArray" | "contains" | "removeElement"
                ) || method.descriptor == "(Ljava/lang/Object;)Z" && method.name == "remove" =>
            {
                let member = self.project(r, Slot::Member);
                self.escape(member);
                None
            }
            _ => None,
        }
    }

    /// Alias analysis can connect two locations after their projections were first seen.
    /// Merge the matching slots before solving element types, including slots on merged entries.
    fn merge_projections(&mut self) {
        loop {
            let mut slots = HashMap::new();
            let mut changed = false;
            for ((n, slot), child) in std::mem::take(&mut self.jdk_slots) {
                let key = (self.find_ro(n), slot);
                if let Some(&other) = slots.get(&key) {
                    if self.find_ro(other) != self.find_ro(child) {
                        self.unify(other, child);
                        changed = true;
                    }
                } else {
                    slots.insert(key, child);
                }
            }
            self.jdk_slots = slots;
            if !changed {
                break;
            }
        }
    }

    fn slot(&self, n: usize, slot: Slot) -> Option<usize> {
        self.jdk_slots.get(&(self.find_ro(n), slot)).copied()
    }

    pub(super) fn collection_group(&self, receiver: usize, method: &MemberRef) -> Option<usize> {
        match operation(method) {
            Operation::Iterator => Some(receiver),
            Operation::View(s) => self.slot(receiver, s),
            Operation::Next => self.slot(receiver, Slot::Member),
            _ => None,
        }
    }

    pub(super) fn collection_element(&self, r: usize, method: &MemberRef) -> Option<usize> {
        match operation(method) {
            Operation::Next | Operation::Read | Operation::Push => Some(r),
            op => self.slot(r, op.read_slot()?),
        }
    }

    fn finish_projections(&mut self) {
        self.merge_projections();
        let plain: HashSet<_> = self
            .plain_collections
            .iter()
            .map(|&n| self.find_ro(n))
            .collect();
        let mut entry_sets = HashSet::new();
        for (&(owner, slot), &child) in &self.jdk_slots {
            if slot != Slot::Member && self.tvars[self.tv_of(owner)].constructed {
                let t = self.tv_of(child);
                self.tvars[t].constructed = true;
                if slot == Slot::Entries {
                    entry_sets.insert(self.find_ro(child));
                }
            }
        }
        for (&(parent, slot), &child) in &self.jdk_slots {
            match slot {
                Slot::Member if plain.contains(&parent) || !entry_sets.contains(&parent) => {
                    let t = self.tv_of(child);
                    self.tvars[t].escaped = true;
                }
                Slot::Member => {}
                _ => {
                    // A view obtained from an unknown map can escape its elements. An
                    // escaped view or entry can mutate the backing map, including setValue.
                    self.bulk_sources.push((parent, child));
                    self.bulk_sources.push((child, parent));
                }
            }
        }
    }

    pub(super) fn map_argument(
        &self,
        n: usize,
        types: &HashMap<usize, Option<Ty>>,
        fx: &Fix<'_>,
    ) -> Option<Arg> {
        let n = self.find_ro(n);
        let map = if self.nodes[n].class == MAP {
            n
        } else {
            self.slot(n, Slot::Member)?
        };
        let root = &self.tvars[self.tv_of(map)];
        if !root.constructed || root.escaped {
            return None;
        }
        let part = |s| {
            let t = self.tv_of(self.slot(map, s)?);
            let ty = types[&t].as_ref().filter(|ty| fx.valid(t, ty))?;
            ty.concrete_arg().map(Box::new)
        };
        Some(Arg::Map {
            key: part(Slot::Key),
            value: part(Slot::Value),
        })
    }

    pub(super) fn finish_collection_escapes(&mut self, classes: &[ClassFile]) {
        let owners = callback_owners(classes);
        let callback = |k: &MethodKey| {
            !k.1.starts_with('<')
                && owners.get(k.0.as_str()).is_some_and(|c| {
                    c.methods.iter().any(|m| {
                        m.name == k.1
                            && m.descriptor == k.2
                            && !m.access_flags.is_static()
                            && !m.access_flags.is_private()
                    })
                })
        };
        let mut unknown = Vec::new();
        for (loc, &n) in &self.at {
            let owner = match loc {
                Loc::Field(c, name, desc) => {
                    if !self
                        .g
                        .fields
                        .contains(&(c.clone(), name.clone(), desc.clone()))
                    {
                        unknown.push(n);
                    }
                    c
                }
                Loc::Local(k, lv) => {
                    if (callback(k) || !self.supplied_params.contains(loc))
                        && self.methods[k]
                            .params
                            .iter()
                            .any(|p| p.slot == lv.slot && p.ir_type.bucket() == lv.bucket)
                    {
                        unknown.push(n);
                    }
                    &k.0
                }
                Loc::Return(k) => {
                    if callback(k) {
                        unknown.push(n);
                    }
                    &k.0
                }
                Loc::Temp(k, _) | Loc::Stack(k, _) => &k.0,
            };
            if self.g.opaque.contains(owner) {
                unknown.push(n);
            }
        }
        for n in unknown {
            self.escape(n);
        }
        self.finish_projections();
        // An unknown implementation of addAll can retain or mutate its input. A modeled
        // implementation only copies elements, so its destination can widen independently.
        loop {
            let mut changed = false;
            for &(dest, source) in &self.bulk_sources {
                let dest = &self.tvars[self.tv_of(dest)];
                let source = self.tv_of(source);
                if (dest.escaped || !dest.constructed) && !self.tvars[source].escaped {
                    self.tvars[source].escaped = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
    }
}

/// Code outside the JAR can invoke an interface method on a client implementation,
/// even when its only visible direct caller supplies a known list. Include inherited
/// implementations when a subclass introduces the external interface.
fn callback_owners(classes: &[ClassFile]) -> HashMap<&str, &ClassFile> {
    let mut by_name: HashMap<_, _> = classes.iter().map(|c| (c.this_class.as_str(), c)).collect();
    let mut exposed = HashSet::new();
    for c in classes {
        let mut seen = HashSet::new();
        let mut todo = vec![c.this_class.as_str()];
        let mut external = false;
        while let Some(name) = todo.pop() {
            if name == OBJECT || !seen.insert(name) {
                continue;
            }
            if let Some(c) = by_name.get(name) {
                todo.extend(c.super_class.as_deref());
                todo.extend(c.interfaces.iter().map(String::as_str));
            } else {
                external = true;
            }
        }
        if external {
            exposed.extend(seen);
        }
    }
    by_name.retain(|name, _| exposed.contains(name));
    by_name
}

impl Generics {
    /// The argument specifically proven by JDK allocation and alias analysis. Other Iterator
    /// implementations can return a sentinel on exhaustion and have their own cast rules.
    pub(super) fn jdk_collection_arg(&self, key: &MethodKey, e: &IrExpr) -> Option<&Arg> {
        let loc = match e {
            IrExpr::Local(lv, _) => Loc::Local(key.clone(), *lv),
            IrExpr::Temp(id, _) => Loc::Temp(key.clone(), *id),
            IrExpr::StackReg(r, _) => Loc::Stack(key.clone(), *r),
            IrExpr::GetStatic { field, .. } | IrExpr::GetField { field, .. } => {
                let (o, n, d) = self.resolve_field(&field.owner, &field.name, &field.descriptor);
                Loc::Field(o, n, d)
            }
            IrExpr::Invoke {
                method,
                receiver: Some(r),
                ..
            } if is_view(method) => {
                let arg = self.jdk_collection_arg(key, r)?;
                return match operation(method) {
                    Operation::Iterator | Operation::View(Slot::Entries) => Some(arg),
                    Operation::Next if matches!(arg, Arg::Map { .. }) => Some(arg),
                    Operation::View(s) => arg.map_part(s),
                    _ => None,
                };
            }
            IrExpr::Invoke { method, .. } => {
                Loc::Return(self.resolve_method(&method.owner, &method.name, &method.descriptor)?)
            }
            IrExpr::CheckCast { expr, target }
                if upcast(&expr.ty(), target) || entry_cast(expr, target) =>
            {
                return self.jdk_collection_arg(key, expr);
            }
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                if matches!(then_expr.as_ref(), IrExpr::Null) {
                    return self.jdk_collection_arg(key, else_expr);
                }
                let a = self.jdk_collection_arg(key, then_expr)?;
                return (matches!(else_expr.as_ref(), IrExpr::Null)
                    || self.jdk_collection_arg(key, else_expr) == Some(a))
                .then_some(a);
            }
            _ => return None,
        };
        self.jdk_collections.get(&loc)
    }
}
