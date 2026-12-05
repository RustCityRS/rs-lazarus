//! Read collection and comparison contracts from JVM Signature attributes.
use super::comparable::{COMPARABLE, COMPARATOR};
use super::{Arg, Generics};
use crate::{MethodEmitCtx, field_type_to_ts, generic_ts, non_null_field_type_to_ts};
use lazarus_classfile::{
    ClassFile, FieldType, MemberRef, parse_field_descriptor, parse_method_descriptor,
};
use lazarus_ir::{IrExpr, IrMethod, IrType, MethodKey};
use std::collections::{BTreeSet, HashMap, HashSet};

const ITERABLE: &str = "java/lang/Iterable";
const ITERATOR: &str = "java/util/Iterator";
const LIST_ITERATOR: &str = "java/util/ListIterator";

pub(crate) fn iteration_interface(class: &str) -> bool {
    matches!(class, ITERABLE | ITERATOR | LIST_ITERATOR)
}

pub(crate) fn parameterized_interface(class: &str) -> bool {
    iteration_interface(class) || matches!(class, COMPARABLE | COMPARATOR)
}

pub(super) fn member_uses_interface(descriptor: &str) -> bool {
    descriptor.contains("Ljava/lang/Iterable;")
        || descriptor.contains("Ljava/util/Iterator;")
        || descriptor.contains("Ljava/util/ListIterator;")
        || descriptor.contains("Ljava/lang/Comparable;")
        || descriptor.contains("Ljava/util/Comparator;")
}

/// Generic member declarations used when Java permits an unchecked assignment at an erased boundary.
#[derive(Default)]
pub(crate) struct Members {
    pub fields: HashMap<MethodKey, FieldType>,
    pub methods: HashMap<MethodKey, MethodArguments>,
    /// Iterator<E>, Iterable<E> and ListIterator<E>, where E is the owning class formal.
    pub variable_fields: HashSet<MethodKey>,
    pub variable_params: HashMap<MethodKey, BTreeSet<usize>>,
    pub variable_results: HashSet<MethodKey>,
    /// An owning class formal passed to its constructor (needed for new Cursor(element)).
    pub variable_ctor_params: HashMap<MethodKey, BTreeSet<usize>>,
}

pub(crate) struct MethodArguments {
    pub params: Vec<Option<FieldType>>,
    pub result: Option<FieldType>,
}

impl Members {
    pub fn collect(classes: &[ClassFile], lifted: &[Vec<IrMethod>]) -> Self {
        let mut members = Self::default();
        for (cf, methods) in classes.iter().zip(lifted) {
            for f in &cf.fields {
                if let Some(arg) = f.signature.as_deref().and_then(declared_argument) {
                    members.fields.insert(
                        (cf.this_class.clone(), f.name.clone(), f.descriptor.clone()),
                        arg,
                    );
                }
            }
            for (m, ir) in cf.methods.iter().zip(methods) {
                if let Some((params, result)) = m.signature.as_deref().and_then(method_arguments)
                    && params.len() == ir.params.len()
                    && (result.is_some() || params.iter().any(Option::is_some))
                {
                    members.methods.insert(
                        (cf.this_class.clone(), m.name.clone(), m.descriptor.clone()),
                        MethodArguments { params, result },
                    );
                }
            }
        }
        members
    }
}

/// A concrete element or comparison operand from a single JVM field type signature.
pub(crate) fn declared_argument(signature: &str) -> Option<FieldType> {
    let (class, args) = signature.strip_prefix('L')?.split_once('<')?;
    if !parameterized_interface(class) {
        return None;
    }
    concrete_argument(args.strip_suffix(">;")?)
}

fn concrete_argument(arg: &str) -> Option<FieldType> {
    // FieldType can express class and array types, but not parameterized arguments,
    // type variables, or wildcards. A primitive may only occur inside an array.
    if !arg.starts_with(['L', '[']) || arg.contains(['<', '>']) {
        return None;
    }
    // ClassTypeSignature separates inner classes with '.', descriptors use '$'.
    if arg.contains('.') {
        parse_field_descriptor(&arg.replace('.', "$")).ok()
    } else {
        parse_field_descriptor(arg).ok()
    }
}

/// End of a type or a formal parameter list, skipping nested type arguments.
fn top_level_end(signature: &str, delimiter: u8) -> Option<usize> {
    let mut depth = 0usize;
    for (i, b) in signature.bytes().enumerate() {
        match b {
            b'<' => depth += 1,
            b'>' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        if b == delimiter && depth == 0 {
            return Some(i + 1);
        }
    }
    None
}

fn skip_formals(signature: &str) -> Option<&str> {
    if signature.starts_with('<') {
        signature.get(top_level_end(signature, b'>')?..)
    } else {
        Some(signature)
    }
}

/// Split one type off the front of a signature. Only the outer type boundaries matter.
fn take_type(signature: &str) -> Option<(&str, &str)> {
    let element = signature.trim_start_matches('[');
    let n = match element.as_bytes().first()? {
        b'L' | b'T' => top_level_end(element, b';')?,
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => 1,
        b'V' if element.len() == signature.len() => 1,
        _ => return None,
    };
    Some(signature.split_at(signature.len() - element.len() + n))
}

pub(super) fn class_argument(signature: &str, interface: &str) -> Option<FieldType> {
    // Ignore mentions in formal bounds, the superclass and other interfaces'
    // type arguments. The erased interface table tells us this class implements it directly.
    let (_, mut interfaces) = take_type(skip_formals(signature)?)?;
    while !interfaces.is_empty() {
        let (iface, rest) = take_type(interfaces)?;
        if iface
            .strip_prefix('L')?
            .split_once('<')
            .is_some_and(|(name, _)| name == interface)
        {
            return declared_argument(iface);
        }
        interfaces = rest;
    }
    None
}

/// Concrete type arguments for each parameter and the result of a method Signature.
pub(crate) fn method_arguments(
    signature: &str,
) -> Option<(Vec<Option<FieldType>>, Option<FieldType>)> {
    let mut rest = skip_formals(signature)?.strip_prefix('(')?;
    let mut params = Vec::new();
    while !rest.starts_with(')') {
        let (param, next) = take_type(rest)?;
        if param == "V" {
            return None;
        }
        params.push(declared_argument(param));
        rest = next;
    }
    let (ret, throws) = take_type(&rest[1..])?;
    if !throws.is_empty() && !throws.starts_with('^') {
        return None;
    }
    Some((params, declared_argument(ret)))
}

/// The declaration describes the TypeScript contract. Java's erased callers may still
/// pollute a parameterized value, so none of these facts authorize removing a JVM checkcast.
impl Generics {
    pub(crate) fn variable_field_owner(&self, field: &MemberRef) -> Option<&str> {
        if self.signature_members.variable_fields.is_empty()
            || !matches!(
                field.descriptor.as_str(),
                "Ljava/lang/Iterable;" | "Ljava/util/Iterator;" | "Ljava/util/ListIterator;"
            )
        {
            return None;
        }
        self.signature_members
            .variable_fields
            .get(&self.resolve_field(&field.owner, &field.name, &field.descriptor))
            .map(|key| key.0.as_str())
    }

    pub(crate) fn variable_parameters(
        &self,
        member: &MemberRef,
    ) -> Option<(&MethodKey, &BTreeSet<usize>)> {
        if self.signature_members.variable_params.is_empty()
            || !member_uses_interface(&member.descriptor)
        {
            return None;
        }
        let key = self.resolve_method(&member.owner, &member.name, &member.descriptor)?;
        self.signature_members.variable_params.get_key_value(&key)
    }

    pub(crate) fn raw_member_bound(&self, owner: &str) -> Option<FieldType> {
        self.bound
            .get(owner)
            .filter(|bound| bound.as_str() != super::OBJECT)
            .cloned()
            .map(FieldType::Object)
    }

    pub(crate) fn declared_interface_arg(&self, class: &str, parent: &str) -> Option<&Arg> {
        self.declared_supertypes.get(class)?.get(parent)
    }
}

fn single_formal(signature: &str) -> Option<(&str, &str)> {
    let formals = signature.strip_prefix('<')?;
    let (name, bound) = formals.split_once(':')?;
    let (bound, rest) = take_type(bound.strip_prefix(':').unwrap_or(bound))?;
    if name.is_empty() || !rest.starts_with('>') {
        return None;
    }
    let class = bound.strip_prefix('L')?.strip_suffix(';')?;
    (!class.contains(['<', '.'])).then_some((name, class))
}

fn parent_arguments<'a>(signature: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
    let mut rest = skip_formals(signature).unwrap_or("");
    std::iter::from_fn(move || {
        while !rest.is_empty() {
            let (parent, next) = take_type(rest)?;
            rest = next;
            if let Some((class, arg)) = parent
                .strip_prefix('L')?
                .strip_suffix(">;")
                .and_then(|inner| inner.split_once('<'))
            {
                return Some((class, arg));
            }
        }
        None
    })
}

/// A single class formal supplied directly to one of the supported iteration interfaces.
fn iteration_of<'a>(signature: &'a str, formal: &str) -> Option<&'a str> {
    let (interface, arg) = signature
        .strip_prefix('L')?
        .strip_suffix(">;")?
        .split_once('<')?;
    (iteration_interface(interface) && arg == formal).then_some(interface)
}

/// Recover a single formal on an iteration class and follow it through client-defined
/// superclasses/interfaces. Unsupported bounds and multi-argument owners retain erasure.
pub(super) fn register_iteration(
    g: &mut Generics,
    classes: &[ClassFile],
    internal: &BTreeSet<String>,
) {
    let mut edges = HashMap::<_, Vec<_>>::new();
    let mut owners = HashSet::new();
    let mut scalar_params = Vec::new();
    let mut parents = vec![ITERABLE, ITERATOR, LIST_ITERATOR];
    for cf in classes {
        let Some(signature) = &cf.signature else {
            continue;
        };
        let formal = single_formal(signature)
            .filter(|(_, bound)| *bound == super::OBJECT || internal.contains(*bound))
            .filter(|(_, bound)| {
                !g.pairs.contains_key(&cf.this_class)
                    && g.bound
                        .get(&cf.this_class)
                        .is_none_or(|other| other == bound)
            });
        if let Some((name, bound)) = formal
            && collect_class_members(
                &mut g.signature_members,
                cf,
                name,
                bound,
                &mut scalar_params,
            )
        {
            g.bound.insert(cf.this_class.clone(), bound.to_owned());
            parents.push(cf.this_class.as_str());
            owners.insert(cf.this_class.as_str());
        }
        for (parent, argument) in parent_arguments(signature) {
            let variable = argument.strip_prefix('T').and_then(|s| s.strip_suffix(';'));
            let (arg, bound) =
                if let Some((_, bound)) = formal.filter(|(name, _)| Some(*name) == variable) {
                    (Arg::Var, Some(bound))
                } else if let Some(ft) = concrete_argument(argument) {
                    let arg = match IrType::from_field_type(&ft) {
                        IrType::Array(elem) => Arg::Array(elem),
                        IrType::Ref(class) => Arg::Class(class),
                        _ => continue,
                    };
                    (arg, None)
                } else {
                    continue;
                };
            edges
                .entry(parent)
                .or_default()
                .push((cf.this_class.as_str(), arg, bound));
        }
    }
    while let Some(parent) = parents.pop() {
        for (class, arg, bound) in edges.remove(parent).into_iter().flatten() {
            g.declared_supertypes
                .entry(class.to_owned())
                .or_default()
                .insert(parent.to_owned(), arg);
            if let Some(bound) = bound {
                g.bound.insert(class.to_owned(), bound.to_owned());
                parents.push(class);
                owners.insert(class);
            }
        }
    }

    g.signature_members.variable_ctor_params.extend(
        scalar_params
            .into_iter()
            .filter(|(key, _)| owners.contains(key.0.as_str())),
    );
}

fn collect_class_members(
    members: &mut Members,
    cf: &ClassFile,
    name: &str,
    bound: &str,
    scalar_params: &mut Vec<(MethodKey, BTreeSet<usize>)>,
) -> bool {
    let formal = format!("T{name};");
    let mut found = false;
    for field in cf.fields.iter().filter(|f| !f.access_flags.is_static()) {
        if field
            .signature
            .as_deref()
            .and_then(|s| iteration_of(s, &formal))
            .is_some()
        {
            found = true;
            members.variable_fields.insert((
                cf.this_class.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ));
        }
    }
    for method in &cf.methods {
        let Some(signature) = method.signature.as_deref() else {
            continue;
        };
        // Method type parameters shadow class formals. Static methods have no class type variable.
        let Some(mut rest) = signature
            .strip_prefix('(')
            .filter(|_| !method.access_flags.is_static())
        else {
            continue;
        };
        let key = (
            cf.this_class.clone(),
            method.name.clone(),
            method.descriptor.clone(),
        );
        let mut ctor_params = BTreeSet::new();
        let mut iterator_params = BTreeSet::new();
        let mut idx = 0;
        while let Some((param, next)) = take_type(rest) {
            if method.name == "<init>" && param == formal {
                ctor_params.insert(idx);
            }
            if iteration_of(param, &formal).is_some() {
                iterator_params.insert(idx);
            }
            rest = next;
            idx += 1;
        }
        // javac can omit synthetic leading constructor parameters from Signature.
        if let Ok(md) = parse_method_descriptor(&method.descriptor)
            && md.params.len() == idx
        {
            if !ctor_params.is_empty()
                && ctor_params
                    .iter()
                    .all(|&i| matches!(&md.params[i], FieldType::Object(c) if c == bound))
            {
                scalar_params.push((key.clone(), ctor_params));
            }
            if !iterator_params.is_empty() {
                found = true;
                members.variable_params.insert(key.clone(), iterator_params);
            }
        }
        if let Some((result, _)) = rest.strip_prefix(')').and_then(take_type)
            && iteration_of(result, &formal).is_some()
        {
            found = true;
            members.variable_results.insert(key);
        }
    }
    found
}

impl MethodEmitCtx<'_> {
    /// At an unchecked write the JVM accepts the erased interface. A TS local can have
    /// inferred a narrower Holder<Page> from new even when javac later uses its raw alias.
    pub(crate) fn raw_iteration_receiver<'v>(
        &self,
        receiver: &IrExpr,
        owner: &str,
        arguments: impl Iterator<Item = &'v IrExpr>,
    ) -> bool {
        let key = self.method_key();
        let source = self.generics.expr_arg(&key, receiver, &self.generic_temps);
        if matches!(receiver, IrExpr::This(_) if owner == self.cf.this_class)
            || source.is_none()
                && self
                    .generics
                    .bound
                    .get(owner)
                    .is_none_or(|bound| bound == super::OBJECT)
                && matches!(receiver, IrExpr::Local(local, _) if self.readonly_params.contains_key(local))
        {
            return false;
        }
        arguments
            .filter(|arg| !matches!(arg, IrExpr::Null))
            .any(|arg| {
                let ty = self.actual_ts_ir_type(arg);
                let inferred = self
                    .generics
                    .expr_arg(&key, arg, &self.generic_temps)
                    .or_else(|| {
                        let IrType::Ref(c) = &ty else { return None };
                        [ITERATOR, ITERABLE, LIST_ITERATOR]
                            .into_iter()
                            .find_map(|iface| {
                                self.generics
                                    .iterator_interface_arg(c, iface)
                                    .or_else(|| self.generics.declared_interface_arg(c, iface))
                            })
                    });
                source.is_none() || inferred != source
            })
    }

    /// A declared Iterator<T> may be returned through a raw JVM reference. Keep the
    /// erased value and describe that conversion only at the TypeScript boundary.
    pub(crate) fn emit_variable_member(
        &mut self,
        expr: &IrExpr,
        ft: &FieldType,
        value: String,
    ) -> String {
        let key = self.method_key();
        if matches!(expr, IrExpr::Null)
            || self.generics.expr_arg(&key, expr, &self.generic_temps) == Some(&Arg::Var)
            || matches!(expr, IrExpr::GetField { receiver, field, .. }
                if matches!(receiver.as_ref(), IrExpr::This(_)) && self.generics.variable_field_owner(field) == Some(self.cf.this_class.as_str()))
            || matches!(expr, IrExpr::Local(lv, _) if self.readonly_params.get(lv).is_some_and(|i|
                self.generics.signature_members.variable_params.get(&key).is_some_and(|params| params.contains(i))))
            || matches!(expr, IrExpr::Invoke { method, receiver: Some(r), .. } if method.name == "iterator" && method.descriptor == "()Ljava/util/Iterator;"
                && matches!(r.as_ref(), IrExpr::Local(lv, _) if self.readonly_params.get(lv).is_some_and(|i|
                    self.generics.signature_members.variable_params.get(&key).is_some_and(|params| params.contains(i)))))
            || matches!(expr, IrExpr::Invoke { method, receiver: Some(receiver), .. }
                if matches!(receiver.as_ref(), IrExpr::This(_))
                    && self.generics.resolve_method(&method.owner, &method.name, &method.descriptor)
                        .is_some_and(|m| self.generics.signature_members.variable_results.contains(&m)))
        {
            return value;
        }
        let ty = if self.expr_is_ts_non_null(expr) {
            non_null_field_type_to_ts(ft, self.resolver, self.internal_classes, self.imports)
        } else {
            field_type_to_ts(ft, self.resolver, self.internal_classes, self.imports)
        };
        let ty = generic_ts(
            ty,
            &IrType::from_field_type(ft),
            Some(&Arg::Var),
            self.generics,
            self.resolver,
            self.internal_classes,
            self.imports,
        );
        format!("({value} as {ty})")
    }
}
