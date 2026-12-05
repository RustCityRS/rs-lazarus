//! Declaration-only recovery of mutable collections stored inside other JDK collections.
//! An erased read can expose a nested container even when its current caller only sees Object.

use super::{
    Analysis, Arg, COLLECTION, ENTRY, Fix, MAP, Slot, Ty, Walk, jdk_collection, map_or_entry,
};
use lazarus_ir::{IrExpr, IrType};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(in crate::generics) struct Nested {
    children: HashMap<(usize, &'static str), usize>,
    /// Any untyped use of an erased read may expose the nested object's contents.
    reads: HashMap<usize, usize>,
    unknown_writes: Vec<usize>,
    /// Copied references and iterators can reach the very same nested object.
    copies: Vec<(usize, usize)>,
    /// Only annotate places related to an actual nested container, including copied elements.
    relevant: HashSet<usize>,
}

fn kind(class: &str) -> Option<&'static str> {
    let c = jdk_collection(class)?;
    if c == ENTRY {
        return None;
    }
    Some(if map_or_entry(c) { MAP } else { COLLECTION })
}

impl Arg {
    pub(super) fn has_nested_class(&self) -> bool {
        match self {
            Self::Parameterized { .. } => true,
            Self::Map { key, value } => {
                key.as_deref().is_some_and(Self::has_nested_class)
                    || value.as_deref().is_some_and(Self::has_nested_class)
            }
            _ => false,
        }
    }
}

impl Walk<'_> {
    fn nested_child(&mut self, source: usize, c: &'static str) -> usize {
        let key = (self.find_ro(source), c);
        if let Some(&n) = self.nested.children.get(&key) {
            return n;
        }
        let n = self.fresh(c.into(), None);
        self.nested.children.insert(key, n);
        n
    }

    pub(in crate::generics) fn erased_collection_read(&mut self, source: usize) -> usize {
        let read = self.fresh(COLLECTION.into(), None);
        let ty = self.tv_of(read);
        self.tvars[ty].constructed = true;
        self.nested.reads.insert(read, source);
        read
    }

    pub(in crate::generics) fn nested_read_cast(
        &mut self,
        read: usize,
        target: &IrType,
    ) -> Option<usize> {
        let IrType::Ref(class) = target else {
            return None;
        };
        let source = *self.nested.reads.get(&read)?;
        if class == ENTRY {
            return Some(self.project(source, Slot::Member));
        }
        Some(self.nested_child(source, kind(class)?))
    }

    pub(super) fn store_nested(&mut self, dest: usize, arg: &IrExpr, value: Option<usize>) {
        if self.analysis != Analysis::NestedCollections {
            return;
        }
        if let (Some(n), IrType::Ref(class)) = (value, arg.ty())
            && let Some(kind) = kind(&class)
        {
            let nested = self.nested_child(dest, kind);
            self.unify(nested, n);
        } else {
            if let Some(n) = value {
                self.escape(n);
            }
            self.expose_nested(dest);
        }
    }

    pub(super) fn expose_nested(&mut self, source: usize) {
        if self.analysis == Analysis::NestedCollections {
            self.nested.unknown_writes.push(source);
        }
    }

    pub(super) fn copy_nested(&mut self, source: usize, dest: usize) {
        if self.analysis == Analysis::NestedCollections {
            self.nested.copies.push((source, dest));
        }
    }

    pub(super) fn finish_nested(&mut self) {
        if self.analysis != Analysis::NestedCollections {
            return;
        }
        let copies = self.nested.copies.clone();
        // Children can themselves be containers and maps can be connected after both
        // projections were first seen. Re-key and join until all aliases agree.
        loop {
            self.merge_projections();
            let mut by_parent = HashMap::new();
            let mut changed = false;
            for ((parent, c), n) in std::mem::take(&mut self.nested.children) {
                let key = (self.find_ro(parent), c);
                if let Some(&other) = by_parent.get(&key) {
                    if self.find_ro(other) != self.find_ro(n) {
                        self.unify(other, n);
                        changed = true;
                    }
                } else {
                    by_parent.insert(key, n);
                }
            }
            self.nested.children = by_parent;
            for &(from, to) in &copies {
                for c in [COLLECTION, MAP] {
                    let a = self.nested.children.get(&(self.find_ro(from), c)).copied();
                    let b = self.nested.children.get(&(self.find_ro(to), c)).copied();
                    if a.is_none() && b.is_none() {
                        continue;
                    }
                    let a = self.nested_child(from, c);
                    let b = self.nested_child(to, c);
                    if self.find_ro(a) != self.find_ro(b) {
                        self.unify(a, b);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let children: Vec<_> = self
            .nested
            .children
            .iter()
            .map(|(&(p, _), &c)| (p, c))
            .collect();
        // Each transfer now links the nested children on both ends. Marking any one child
        // unknown therefore applies across an entire copy chain, in either traversal order.
        let unknown: HashSet<_> = self
            .nested
            .unknown_writes
            .iter()
            .map(|&n| self.find_ro(n))
            .collect();
        for (parent, child) in children {
            if unknown.contains(&parent)
                || (self.nested.children.contains_key(&(parent, MAP))
                    && self.nested.children.contains_key(&(parent, COLLECTION)))
            {
                self.escape(child);
            }
            self.bulk_sources.push((parent, child));
            self.nested.relevant.insert(parent);
            self.nested.relevant.insert(self.find_ro(child));
        }
        let mut edges = copies;
        for (&(owner, slot), &child) in &self.jdk_slots {
            if matches!(slot, Slot::Value | Slot::Key) {
                edges.push((child, owner));
            }
        }
        loop {
            let before = self.nested.relevant.len();
            for &(from, to) in &edges {
                if self.nested.relevant.contains(&self.find_ro(from)) {
                    self.nested.relevant.insert(self.find_ro(to));
                }
            }
            if self.nested.relevant.len() == before {
                break;
            }
        }
        for (&read, &source) in &self.nested.reads {
            for c in [COLLECTION, MAP] {
                if let Some(&child) = self.nested.children.get(&(self.find_ro(source), c)) {
                    self.bulk_sources.push((read, child));
                }
            }
            if let Some(entry) = self.slot(source, Slot::Member) {
                self.bulk_sources.push((read, entry));
            }
        }
    }

    pub(in crate::generics) fn nested_loc_arg(
        &self,
        n: usize,
        types: &HashMap<usize, Option<Ty>>,
        fx: &Fix<'_>,
    ) -> Option<Arg> {
        if !self.nested.relevant.contains(&self.find_ro(n)) {
            return None;
        }
        self.nested_arg(n, types, fx, &mut Vec::new())
    }

    fn nested_arg(
        &self,
        n: usize,
        types: &HashMap<usize, Option<Ty>>,
        fx: &Fix<'_>,
        parents: &mut Vec<usize>,
    ) -> Option<Arg> {
        let n = self.find_ro(n);
        let t = self.tv_of(n);
        if parents.len() >= 5
            || parents.contains(&n)
            || self.tvars[t].escaped
            || !self.tvars[t].constructed
        {
            return None;
        }
        parents.push(n);
        let mut element = |owner: usize| {
            let owner = self.find_ro(owner);
            let t = self.tv_of(owner);
            let arg = types
                .get(&t)?
                .as_ref()
                .filter(|ty| fx.valid(t, ty))?
                .concrete_arg()?;
            if let Arg::Class(class) = &arg
                && let Some(c) = kind(class)
                && let Some(&child) = self.nested.children.get(&(owner, c))
                && let Some(inner) = self.nested_arg(child, types, fx, parents)
            {
                return Some(Arg::Parameterized {
                    class: class.clone(),
                    arg: Box::new(inner),
                });
            }
            Some(arg)
        };
        let result = if self.nodes[n].class == MAP {
            let key = self.slot(n, Slot::Key).and_then(&mut element).map(Box::new);
            let value = self.slot(n, Slot::Value).and_then(element).map(Box::new);
            (key.is_some() || value.is_some()).then_some(Arg::Map { key, value })
        } else {
            element(n)
        };
        parents.pop();
        result
    }
}
