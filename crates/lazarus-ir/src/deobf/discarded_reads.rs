//! What remains observable when the result of an instance field read is discarded.

use super::{
    MethodKey, StaticFieldKey, dead_field_rhs_has_side_effect, find_closed_internal_methods,
    find_readonly_params,
};
use crate::temps::{stmt_exprs, term_visit, visit_exprs_pub};
use crate::types::{ClassHierarchy, InvokeKind, IrExpr, IrMethod, IrStmt, IrType, LocalVar};
use lazarus_classfile::{AccessFlags, ClassFile, Instruction, MemberRef};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) struct DiscardedReads<'a> {
    hierarchy: &'a ClassHierarchy,
    plain: HashSet<StaticFieldKey>,
    /// Written once and already non-null before the constructor can publish its receiver.
    initialized: HashSet<StaticFieldKey>,
    args: HashMap<MethodKey, BTreeSet<usize>>,
}

impl<'a> DiscardedReads<'a> {
    pub(super) fn analyze(
        classes: &[ClassFile],
        methods: &[Vec<IrMethod>],
        hierarchy: &'a ClassHierarchy,
    ) -> Self {
        let mut facts = Self {
            hierarchy,
            plain: HashSet::new(),
            initialized: HashSet::new(),
            args: HashMap::new(),
        };
        let by_name: HashMap<_, _> = classes.iter().map(|c| (c.this_class.as_str(), c)).collect();
        let closed = find_closed_internal_methods(classes, hierarchy);
        let mut candidates = HashSet::new();
        for (cf, irs) in classes.iter().zip(methods) {
            if cf.methods.iter().any(|m| m.access_flags.is_native())
                || cf.this_class == "sign/signlink"
            {
                continue;
            }
            for f in &cf.fields {
                if !f
                    .access_flags
                    .has(AccessFlags::STATIC | AccessFlags::VOLATILE_OR_BRIDGE)
                {
                    facts.plain.insert((
                        cf.this_class.clone(),
                        f.name.clone(),
                        f.descriptor.clone(),
                    ));
                }
            }
            let internal_base = internal_object_base(cf, &by_name);
            let mut ctors = irs.iter().filter(|m| m.method_name == "<init>");
            if let Some(ctor) = ctors.next()
                && ctors.next().is_none()
                && internal_base
            {
                facts.collect_initialized(ctor, &by_name);
            }
            // For a final class with no interface or external base, closed virtual methods
            // can only be invoked through their declaring owner. Constructors are always exact.
            let exact_virtual = cf.access_flags.is_final() && internal_base;
            for m in irs {
                if (m.method_name == "<init>" || exact_virtual)
                    && m.params
                        .iter()
                        .any(|p| matches!(p.ir_type, IrType::Ref(_) | IrType::Array(_)))
                    && m.blocks.iter().flat_map(|b| &b.stmts).any(|s| match s {
                        IrStmt::PutField { value, .. } | IrStmt::PutStatic { value, .. } | IrStmt::Expr(value) =>
                            matches!(discarded_operand(value), IrExpr::GetField { receiver, .. } if !matches!(receiver.as_ref(), IrExpr::This(_))),
                        _ => false,
                    })
                {
                    let key = (
                        m.class_name.clone(),
                        m.method_name.clone(),
                        m.descriptor.clone(),
                    );
                    if closed.contains(&key) {
                        candidates.insert(key);
                    }
                }
            }
        }
        facts.initialized.retain(|k| facts.plain.contains(k));
        let mut written = HashSet::new();
        for b in methods.iter().flatten().flat_map(|m| &m.blocks) {
            let mut call = |e: &IrExpr| {
                let (owner, name, desc, args) = match e {
                    IrExpr::Invoke { method, args, .. } => (
                        &method.owner,
                        method.name.as_str(),
                        &method.descriptor,
                        args,
                    ),
                    IrExpr::NewObject {
                        class,
                        ctor_desc,
                        args,
                    } => (class, "<init>", ctor_desc, args),
                    _ => return,
                };
                let key = (owner.clone(), name.to_owned(), desc.clone());
                if candidates.contains(&key) {
                    let indices = facts
                        .args
                        .entry(key)
                        .or_insert_with(|| (0..args.len()).collect());
                    indices.retain(|i| args.get(*i).is_some_and(non_null_value));
                }
            };
            for s in &b.stmts {
                if let IrStmt::PutField { field, .. } = s
                    && field.descriptor.starts_with(['L', '['])
                {
                    let key = field_key(hierarchy, field);
                    if facts.initialized.contains(&key) && !written.insert(key.clone()) {
                        facts.initialized.remove(&key);
                    }
                }
                for e in stmt_exprs(s) {
                    visit_exprs_pub(e, &mut call);
                }
            }
            term_visit(&b.terminator, &mut call);
        }
        facts
    }

    fn collect_initialized(&mut self, ctor: &IrMethod, classes: &HashMap<&str, &ClassFile>) {
        let Some(entry) = ctor.blocks.first() else {
            return;
        };
        if !entry.exception_edges.is_empty()
            || ctor.blocks.iter().any(|b| {
                b.terminator.successors().contains(&entry.id)
                    || b.exception_edges
                        .iter()
                        .any(|edge| edge.handler_block == entry.id)
            })
        {
            return;
        }
        let mut assigned = HashSet::new();
        for stmt in &entry.stmts {
            let (value, target) = match stmt {
                IrStmt::Expr(IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    receiver: Some(r),
                    method,
                    args,
                    ..
                }) if matches!(r.as_ref(), IrExpr::This(_))
                    && method.name == "<init>"
                    && method.descriptor == "()V"
                    && args.is_empty()
                    && trivial_super(&method.owner, classes) =>
                {
                    continue;
                }
                IrStmt::PutField {
                    receiver: IrExpr::This(_),
                    field,
                    value,
                } => (value, Some(field)),
                IrStmt::Expr(value)
                | IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. } => (value, None),
                _ => break,
            };
            // The RHS runs before the assignment. Reaching a call on this.f proves the
            // earlier value of f was non-null before the receiver could escape.
            if let Some(checked) = called_this_field(value)
                && assigned.contains(checked)
            {
                self.initialized.insert(field_key(self.hierarchy, checked));
            }
            if contains_this(value) {
                break;
            }
            if let Some(field) = target
                && field.owner == ctor.class_name
                && field.descriptor.starts_with(['L', '['])
            {
                assigned.insert(field);
                if non_null_value(value) {
                    self.initialized.insert(field_key(self.hierarchy, field));
                }
            }
        }
    }

    pub(super) fn is_plain(&self, field: &MemberRef) -> bool {
        self.plain.contains(&field_key(self.hierarchy, field))
    }

    pub(super) fn non_null_params(&self, method: &IrMethod) -> HashSet<LocalVar> {
        let key = (
            method.class_name.clone(),
            method.method_name.clone(),
            method.descriptor.clone(),
        );
        match self.args.get(&key) {
            Some(args) if !args.is_empty() => find_readonly_params(method)
                .into_iter()
                .filter_map(|(local, i)| args.contains(&i).then_some(local))
                .collect(),
            _ => HashSet::new(),
        }
    }

    pub(super) fn discard(
        &self,
        value: &IrExpr,
        owner: &str,
        params: &HashSet<LocalVar>,
        before: &[IrStmt],
        factories: &HashSet<MethodKey>,
    ) -> Option<IrStmt> {
        let value = discarded_operand(value);
        let IrExpr::GetField {
            receiver, field, ..
        } = value
        else {
            return dead_field_rhs_has_side_effect(value, factories)
                .then(|| IrStmt::Expr(value.clone()));
        };
        if !self.is_plain(field) {
            return Some(IrStmt::Expr(value.clone()));
        }
        let known = |e: &IrExpr| self.known_non_null(e, owner, params, before);
        let mut receiver = receiver.as_ref();
        // A checked field cannot be null, but the object we would read it from still can.
        while let IrExpr::GetField { receiver: base, .. } = receiver
            && known(receiver)
        {
            receiver = base;
        }
        if known(receiver) {
            // An allocation can still have effects even though its result is non-null.
            return (!receiver.is_pure_atom() && !matches!(receiver, IrExpr::Local(..)))
                .then(|| IrStmt::Expr(receiver.clone()));
        }
        Some(IrStmt::Expr(checked_receiver(receiver, &known)))
    }

    /// Non-null if evaluation completes. Effects of evaluating the receiver are separate.
    fn known_non_null(
        &self,
        e: &IrExpr,
        owner: &str,
        params: &HashSet<LocalVar>,
        before: &[IrStmt],
    ) -> bool {
        match e {
            IrExpr::Local(l, _) => params.contains(l),
            IrExpr::GetField {
                receiver, field, ..
            } => {
                let key = field_key(self.hierarchy, field);
                if !self.plain.contains(&key) {
                    return false;
                }
                if key.0 != owner && self.initialized.contains(&key) {
                    return true;
                }
                if matches!(receiver.as_ref(), IrExpr::This(_)) {
                    // Only cross ordinary writes on this object. A call, aliasing store or
                    // class initializer could change the field after the assignment.
                    for s in before.iter().rev() {
                        let IrStmt::PutField {
                            receiver: IrExpr::This(_),
                            field: target,
                            value,
                        } = s
                        else {
                            break;
                        };
                        if field_key(self.hierarchy, target) == key {
                            return non_null_value(value)
                                || matches!(value, IrExpr::Local(l, _) if params.contains(l));
                        }
                        if !self.is_plain(target) || !self.simple_rhs(value) {
                            break;
                        }
                    }
                }
                false
            }
            _ => non_null_value(e),
        }
    }

    fn simple_rhs(&self, e: &IrExpr) -> bool {
        match e {
            IrExpr::Local(_, _) | IrExpr::StackReg(_, _) => true,
            IrExpr::BinOp { lhs, rhs, .. } => self.simple_rhs(lhs) && self.simple_rhs(rhs),
            IrExpr::UnOp { operand, .. } => self.simple_rhs(operand),
            IrExpr::GetField {
                receiver, field, ..
            } => self.is_plain(field) && self.simple_rhs(receiver),
            _ => e.is_pure_atom(),
        }
    }
}

/// Check each potentially null receiver at the original read, including an inner receiver
/// that would otherwise throw a JavaScript TypeError before the outer null check runs.
fn checked_receiver(value: &IrExpr, known: &impl Fn(&IrExpr) -> bool) -> IrExpr {
    let expr = match value {
        IrExpr::GetField {
            field,
            receiver,
            ty,
        } => IrExpr::GetField {
            field: field.clone(),
            receiver: Box::new(checked_receiver(receiver, known)),
            ty: ty.clone(),
        },
        _ => value.clone(),
    };
    if known(value) {
        return expr;
    }
    IrExpr::Invoke {
        kind: InvokeKind::Static,
        method: MemberRef {
            owner: "java/util/Objects".into(),
            name: "requireNonNull".into(),
            descriptor: "(Ljava/lang/Object;)Ljava/lang/Object;".into(),
            is_interface: false,
        },
        receiver: None,
        args: vec![expr],
        ret_ty: value.ty(),
    }
}

pub(super) fn field_key(hierarchy: &ClassHierarchy, field: &MemberRef) -> StaticFieldKey {
    (
        hierarchy.field_owner(field).to_owned(),
        field.name.clone(),
        field.descriptor.clone(),
    )
}

/// JVM numeric conversions and negations cannot throw. Only their operand matters
/// when, for example, an int field was narrowed to a dead byte.
fn discarded_operand(mut value: &IrExpr) -> &IrExpr {
    while let IrExpr::UnOp { operand, .. } = value {
        value = operand;
    }
    value
}

fn non_null_value(e: &IrExpr) -> bool {
    matches!(
        e,
        IrExpr::This(_)
            | IrExpr::StringConst(_)
            | IrExpr::ClassConst(_)
            | IrExpr::NewObject { .. }
            | IrExpr::NewExternal { .. }
            | IrExpr::NewArray { .. }
            | IrExpr::ArrayInit { .. }
            | IrExpr::MultiANewArray { .. }
    )
}

fn contains_this(e: &IrExpr) -> bool {
    let mut seen = false;
    visit_exprs_pub(e, &mut |part| seen |= matches!(part, IrExpr::This(_)));
    seen
}

fn called_this_field(e: &IrExpr) -> Option<&MemberRef> {
    let IrExpr::Invoke {
        receiver: Some(r),
        args,
        ..
    } = e
    else {
        return None;
    };
    let IrExpr::GetField {
        receiver, field, ..
    } = r.as_ref()
    else {
        return None;
    };
    (matches!(receiver.as_ref(), IrExpr::This(_)) && !args.iter().any(contains_this))
        .then_some(field)
}

fn trivial_super<'a>(mut name: &'a str, classes: &HashMap<&str, &'a ClassFile>) -> bool {
    for _ in 0..=classes.len() {
        if name == "java/lang/Object" {
            return true;
        }
        let Some(cf) = classes.get(name) else {
            return false;
        };
        let Some(code) = cf
            .methods
            .iter()
            .find(|m| m.name == "<init>" && m.descriptor == "()V")
            .and_then(|m| m.code.as_ref())
        else {
            return false;
        };
        let [load, call, ret] = code.instructions.as_slice() else {
            return false;
        };
        let (Instruction::ALoad(0), Instruction::InvokeSpecial(i), Instruction::Return) =
            (&load.op, &call.op, &ret.op)
        else {
            return false;
        };
        let Ok(m) = cf.constant_pool.method_ref(*i) else {
            return false;
        };
        let Some(parent) = cf.super_class.as_deref() else {
            return false;
        };
        if !code.exception_table.is_empty()
            || m.owner != parent
            || m.name != "<init>"
            || m.descriptor != "()V"
        {
            return false;
        }
        name = parent;
    }
    false
}

fn internal_object_base<'a>(mut cf: &'a ClassFile, classes: &HashMap<&str, &'a ClassFile>) -> bool {
    for _ in 0..=classes.len() {
        if !cf.interfaces.is_empty() {
            return false;
        }
        let Some(parent) = cf.super_class.as_deref() else {
            return false;
        };
        if parent == "java/lang/Object" {
            return true;
        }
        let Some(base) = classes.get(parent) else {
            return false;
        };
        cf = base;
    }
    false
}
