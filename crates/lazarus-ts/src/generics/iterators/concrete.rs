//! Element types established by the values an erased method can actually return.

use super::{
    Arg, FACTORY, Generics, ITERABLE, ITERATOR, LIST_ITERATOR, NEXT, key, location, returns,
};
use crate::generics::{Loc, MethodKey, OBJECT};
use lazarus_classfile::ClassFile;
use lazarus_ir::{IrExpr, IrMethod, IrStmt, IrType};
use std::collections::{BTreeSet, HashMap, HashSet};

/// Trace every definition of an erased local, including incoming stack values at joins.
/// A cursor factory and next() have no parameters, so every returned local has a producer.
pub(super) fn sources(m: &IrMethod) -> Option<Vec<&IrExpr>> {
    let k = key(m);
    let mut definitions = HashMap::<Loc, Vec<&IrExpr>>::new();
    for stmt in m.blocks.iter().flat_map(|b| &b.stmts) {
        let (loc, value) = match stmt {
            IrStmt::AssignLocal { dst, value } => (Loc::Local(k.clone(), *dst), value),
            IrStmt::AssignTemp { id, value, .. } => (Loc::Temp(k.clone(), *id), value),
            IrStmt::AssignStackReg { reg, value, .. } => (Loc::Stack(k.clone(), *reg), value),
            _ => continue,
        };
        definitions.entry(loc).or_default().push(value);
    }
    let mut pending: Vec<_> = returns(m).collect();
    let mut seen = HashSet::new();
    let mut leaves = Vec::new();
    while let Some(expr) = pending.pop() {
        match expr {
            IrExpr::Null => {}
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                pending.extend([then_expr.as_ref(), else_expr.as_ref()]);
            }
            IrExpr::Local(..) | IrExpr::Temp(..) | IrExpr::StackReg(..) => {
                let loc = location(&k, expr)?;
                if seen.insert(loc.clone()) {
                    pending.extend(definitions.get(&loc)?.iter().copied());
                }
            }
            _ => leaves.push(expr),
        }
    }
    (!leaves.is_empty()).then_some(leaves)
}

fn element_type(e: &IrExpr) -> Option<Arg> {
    match e.ty() {
        IrType::Ref(c) if c != OBJECT => Some(Arg::Class(c)),
        IrType::Array(elem) => Some(Arg::Array(elem)),
        _ => None,
    }
}

pub(super) struct Hierarchy<'a> {
    ordered: &'a [ClassFile],
    classes: HashMap<&'a str, &'a ClassFile>,
}

impl<'a> Hierarchy<'a> {
    pub(super) fn new(classes: &'a [ClassFile]) -> Self {
        Self {
            ordered: classes,
            classes: classes.iter().map(|c| (c.this_class.as_str(), c)).collect(),
        }
    }

    fn ancestors(&self, c: &'a ClassFile) -> HashSet<&'a str> {
        let mut visited = HashSet::new();
        let mut pending = vec![c.this_class.as_str()];
        while let Some(name) = pending.pop() {
            if name == LIST_ITERATOR {
                visited.insert(ITERATOR);
            }
            if name == super::list_bridges::ARRAY_LIST {
                visited.insert(ITERABLE);
            }
            if visited.insert(name)
                && let Some(cf) = self.classes.get(name)
            {
                pending.extend(
                    cf.super_class
                        .iter()
                        .chain(&cf.interfaces)
                        .map(String::as_str),
                );
            }
        }
        visited
    }

    fn method_owner(&self, mut cf: &'a ClassFile, name: &str, desc: &str) -> Option<&'a str> {
        loop {
            if cf
                .methods
                .iter()
                .any(|m| !m.access_flags.is_static() && m.name == name && m.descriptor == desc)
            {
                return Some(&cf.this_class);
            }
            cf = self.classes.get(cf.super_class.as_deref()?)?;
        }
    }

    fn common(&self, args: &[&Arg]) -> Option<Arg> {
        let first = *args.first()?;
        if args.iter().all(|a| *a == first) {
            return Some(first.clone());
        }
        let mut classes = args.iter().map(|arg| match arg {
            Arg::Class(name) => self.classes.get(name.as_str()).copied(),
            _ => None,
        });
        let mut common = self.ancestors(classes.next()??);
        for cf in classes {
            let ancestors = self.ancestors(cf?);
            common.retain(|name| ancestors.contains(name));
        }
        common.remove(OBJECT);
        // A unique most-specific type may be an interface implemented by otherwise unrelated
        // classes. When two unrelated bounds fit, the erased result gives no reason to pick one.
        let mut candidates = common.clone();
        for name in &common {
            if let Some(cf) = self.classes.get(name) {
                for ancestor in self.ancestors(cf) {
                    if ancestor != *name {
                        candidates.remove(ancestor);
                    }
                }
            }
        }
        (candidates.len() == 1).then(|| Arg::Class((*candidates.iter().next().unwrap()).to_owned()))
    }

    /// A call through an ancestor may dispatch to any concrete descendant. Include inherited
    /// implementations and block the whole family if even one implementation is unresolved.
    fn families(
        &self,
        interface: &str,
        name: &str,
        desc: &str,
        direct: &HashMap<String, Arg>,
    ) -> HashMap<String, Arg> {
        let mut answers = HashMap::<&str, Option<Vec<&Arg>>>::new();
        for cf in self
            .ordered
            .iter()
            .filter(|c| !c.access_flags.is_interface())
        {
            let ancestors = self.ancestors(cf);
            if !ancestors.contains(interface) {
                continue;
            }
            let source = self.method_owner(cf, name, desc);
            // A concrete body on an abstract class is also emitted and must match its declaration.
            if cf.access_flags.is_abstract()
                && !cf.methods.iter().any(|m| {
                    !m.access_flags.is_static()
                        && !m.access_flags.is_abstract()
                        && m.name == name
                        && m.descriptor == desc
                })
            {
                continue;
            }
            let arg = direct
                .get(&cf.this_class)
                .or_else(|| source.and_then(|c| direct.get(c)));
            for ancestor in ancestors {
                let Some(base) = self.classes.get(ancestor) else {
                    continue;
                };
                if !self.ancestors(base).contains(interface)
                    || base.access_flags.is_interface()
                        && base.methods.iter().any(|m| {
                            m.name == name && m.descriptor == desc && !m.access_flags.is_abstract()
                        })
                {
                    // A default body can be selected by a descendant without a class implementation.
                    continue;
                }
                let entry = answers.entry(ancestor).or_insert_with(|| Some(Vec::new()));
                match (entry.as_mut(), arg) {
                    (Some(types), Some(arg)) => types.push(arg),
                    (_, None) => *entry = None,
                    _ => {}
                }
            }
        }
        answers
            .into_iter()
            .filter_map(|(c, types)| Some((c.to_owned(), self.common(&types?)?)))
            .collect()
    }

    pub(super) fn infer_next(
        &self,
        g: &mut Generics,
        classes: &[ClassFile],
        methods: &[Vec<IrMethod>],
    ) {
        let mut direct = HashMap::new();
        let mut previous = HashMap::new();
        for (cf, ms) in classes.iter().zip(methods) {
            if let Some(m) = ms
                .iter()
                .find(|m| !m.is_static && m.method_name == "previous" && m.descriptor == NEXT)
                && self.ancestors(cf).contains(LIST_ITERATOR)
                && let Some(arg) = self.returned_element(m)
            {
                previous.insert(cf.this_class.clone(), arg);
            }
            let Some(m) = ms
                .iter()
                .find(|m| !m.is_static && m.method_name == "next" && m.descriptor == NEXT)
            else {
                continue;
            };
            if cf.access_flags.is_interface() || !self.ancestors(cf).contains(ITERATOR) {
                continue;
            }
            if g.bound.get(&cf.this_class).is_some_and(|b| b == OBJECT) && g.is_elem_return(&key(m))
            {
                // The container pass already gives the implementation a next(): T signature.
                // This contract alone cannot prove that a caller's runtime cast is redundant.
                g.iterator_parameter_contracts.insert(cf.this_class.clone());
            }
            if g.iterator_candidates.contains(&cf.this_class)
                || g.iterator_views.contains(&cf.this_class)
            {
                continue;
            }
            if let Some(arg) = self.returned_element(m) {
                direct.insert(cf.this_class.clone(), arg);
            }
        }
        g.iterator_elements = self.families(ITERATOR, "next", NEXT, &direct);
        for (owner, prev) in self.families(LIST_ITERATOR, "previous", NEXT, &previous) {
            if let Some(next) = g.iterator_elements.get(&owner)
                && let Some(arg) = self.common(&[next, &prev])
            {
                g.list_iterator_elements.insert(owner, arg);
            }
        }
    }

    fn returned_element(&self, m: &IrMethod) -> Option<Arg> {
        let types = sources(m)?
            .into_iter()
            .map(element_type)
            .collect::<Option<Vec<_>>>()?;
        self.common(&types.iter().collect::<Vec<_>>())
    }

    pub(super) fn infer_aliases(&self, g: &mut Generics) {
        let mut unresolved: Vec<_> = self
            .ordered
            .iter()
            .filter(|c| {
                c.access_flags.is_interface() && c.signature.is_none() && c.interfaces.len() == 1
            })
            .collect();
        loop {
            let before = unresolved.len();
            unresolved.retain(|cf| {
                let parent = &cf.interfaces[0];
                let protocol = match parent.as_str() {
                    ITERABLE => ITERABLE,
                    ITERATOR => ITERATOR,
                    name => match g.iteration_aliases.get(name) {
                        Some(protocol) => *protocol,
                        None => return true,
                    },
                };
                if cf.methods.iter().any(|m| {
                    !m.access_flags.is_static()
                        && !(m.access_flags.is_abstract()
                            && match protocol {
                                ITERABLE => m.name == "iterator" && m.descriptor == FACTORY,
                                _ => matches!(
                                    (m.name.as_str(), m.descriptor.as_str()),
                                    ("next", NEXT) | ("hasNext", "()Z") | ("remove", "()V")
                                ),
                            })
                }) {
                    return false;
                }
                // Independent subinterfaces can bind distinct elements even when only one
                // implementation of the forwarding interface is present in the gamepack.
                g.iteration_aliases.insert(cf.this_class.clone(), protocol);
                g.bound.insert(cf.this_class.clone(), OBJECT.to_owned());
                if protocol == ITERABLE {
                    g.iterator_factories.remove(&cf.this_class);
                    let k = (
                        cf.this_class.clone(),
                        "iterator".to_owned(),
                        FACTORY.to_owned(),
                    );
                    g.args.insert(Loc::Return(k), Arg::Var);
                } else {
                    g.iterator_elements.remove(&cf.this_class);
                    g.elem_returns.insert((
                        cf.this_class.clone(),
                        "next".to_owned(),
                        NEXT.to_owned(),
                    ));
                }
                false
            });
            if unresolved.len() == before {
                break;
            }
        }
    }

    pub(super) fn inherit_factories(&self, g: &mut Generics) {
        let inherited = self.families(ITERABLE, "iterator", FACTORY, &g.iterator_factories);
        for (owner, arg) in inherited {
            if arg == Arg::Var || g.iterator_factories.contains_key(&owner) {
                continue;
            }
            let k = (owner.clone(), "iterator".into(), FACTORY.into());
            g.args.insert(Loc::Return(k), arg.clone());
            // The common element type says nothing about whether an override reuses its cursor.
            g.shared_iterator_factories.insert(owner.clone());
            g.iterator_factories.insert(owner, arg);
        }
    }

    pub(super) fn infer_list_declarations(
        &self,
        g: &mut Generics,
        classes: &[ClassFile],
        methods: &[Vec<IrMethod>],
    ) {
        let direct: HashMap<_, _> = classes
            .iter()
            .zip(methods)
            .filter_map(|(cf, ms)| {
                Some((
                    cf.this_class.clone(),
                    super::list_bridges::argument(cf, ms)?,
                ))
            })
            .collect();
        if direct.is_empty() {
            return;
        }
        let mut sources = g.iterator_factories.clone();
        sources.extend(direct.clone());
        let contracts = self.families(ITERABLE, "iterator", FACTORY, &sources);
        for (c, arg) in contracts {
            if direct.contains_key(&c) || self.classes[c.as_str()].access_flags.is_interface() {
                g.list_declarations.insert(c, arg);
            }
        }
    }

    pub(super) fn infer_suspension(
        &self,
        g: &mut Generics,
        classes: &[ClassFile],
        methods: &[Vec<IrMethod>],
        async_methods: &BTreeSet<MethodKey>,
    ) {
        // Interop types must also fit the slow path of a maybe-async virtual family.
        for cf in classes {
            if self.method_owner(cf, "next", NEXT).is_some_and(|owner| {
                async_methods.contains(&(owner.to_owned(), "next".into(), NEXT.into()))
            }) {
                g.suspending_cursors
                    .extend(self.ancestors(cf).into_iter().map(str::to_owned));
            }
        }
        if g.suspending_cursors.is_empty() {
            return;
        }
        let mut pending: Vec<_> = classes
            .iter()
            .zip(methods)
            .flat_map(|(cf, ms)| {
                ms.iter()
                    .filter(|m| {
                        !m.is_static && m.method_name == "iterator" && m.descriptor == FACTORY
                    })
                    .filter_map(move |m| Some((cf, sources(m)?)))
            })
            .collect();
        loop {
            let before = pending.len();
            pending.retain(|(cf, values)| {
                if values.iter().any(|e| {
                    if let IrExpr::Invoke { method, .. } = e
                        && method.name == "iterator"
                        && method.descriptor == FACTORY
                    {
                        return g.suspending_factory_cursors.contains(&method.owner);
                    }
                    matches!(e.ty(), IrType::Ref(c) if g.suspending_cursors.contains(&c))
                }) {
                    g.suspending_factory_cursors
                        .extend(self.ancestors(cf).into_iter().map(str::to_owned));
                    false
                } else {
                    true
                }
            });
            if pending.len() == before {
                break;
            }
        }
        for cf in classes {
            if self
                .method_owner(cf, "iterator", FACTORY)
                .is_some_and(|c| g.suspending_factory_cursors.contains(c))
            {
                g.suspending_factory_cursors.insert(cf.this_class.clone());
            }
        }
    }
}
