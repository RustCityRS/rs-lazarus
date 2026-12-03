//! What a field's declaration can say about it: `readonly` when nothing but its declaration (or,
//! for an instance field, its class's constructor) ever writes it, and no default value when
//! every construction assigns it before anything could read it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::Hash;

use lazarus_cfg::{StructuredStmt, structure_method};
use lazarus_classfile::ClassFile;
use lazarus_ir::{InvokeKind, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator};

/// declaring class, name, descriptor
pub type FieldKey = (String, String, String);

#[derive(Default)]
pub struct FieldFacts {
    /// Fields written only by their declaration or, for an instance field, by the constructor of
    /// the class declaring it.
    pub readonly: HashSet<FieldKey>,
    /// Instance fields the constructor assigns before anything could read them, so their
    /// default value is never seen.
    pub ctor_assigned: HashSet<FieldKey>,
    /// Length shared by every non-null array ever assigned to the field.
    pub array_lengths: HashMap<FieldKey, i32>,
    /// Arrays allocated at declaration whose only null writes occur during terminal teardown.
    pub non_null_until_shutdown: HashSet<FieldKey>,
}

pub(crate) fn allocation_length(value: &IrExpr) -> Option<i32> {
    let size = match value {
        IrExpr::NewArray { length, .. } => length.as_ref(),
        IrExpr::MultiANewArray { dims, .. } => dims.first()?,
        IrExpr::ArrayInit { elements, .. } => return i32::try_from(elements.len()).ok(),
        _ => return None,
    };
    match size {
        IrExpr::IntConst(n) if *n >= 0 => Some(*n),
        _ => None,
    }
}

/// Keep a length only when every non-null definition agrees, including definitions of unknown size.
pub(super) fn record_array_length<K: Eq + Hash>(
    lengths: &mut HashMap<K, Option<i32>>,
    key: K,
    size: Option<i32>,
) {
    let known = lengths.entry(key).or_insert(size);
    if *known != size {
        *known = None;
    }
}

struct Declared {
    fields: HashSet<FieldKey>,
    supers: HashMap<String, String>,
}

impl Declared {
    fn resolve(&self, owner: &str, name: &str, desc: &str) -> Option<FieldKey> {
        let mut c = owner.to_string();
        for _ in 0..64 {
            let key = (c.clone(), name.to_string(), desc.to_string());
            if self.fields.contains(&key) {
                return Some(key);
            }
            c = self.supers.get(&c)?.clone();
        }
        None
    }
}

/// `native_ctor` maps a class to the descriptor of the `<init>` emitted as its TypeScript
/// `constructor`, and `optional_ctor` holds the classes whose constructor body may not run (it
/// runs only when its optional argument is passed). Fields can also be written behind the
/// program's back: any field of a class in `jni` by its native code, and a static field of a
/// class in `reflected` by reflection (the reflection checks' `Field.setInt(null, v)`; nothing
/// sets a client object's field reflectively), so those are never `readonly`.
pub fn find_field_facts(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    native_ctor: &HashMap<String, String>,
    optional_ctor: &HashSet<String>,
    jni: &BTreeSet<String>,
    reflected: &BTreeSet<String>,
    initializers: &HashMap<FieldKey, IrExpr>,
) -> FieldFacts {
    let declared = Declared {
        fields: classes
            .iter()
            .flat_map(|cf| {
                cf.fields
                    .iter()
                    .map(|f| (cf.this_class.clone(), f.name.clone(), f.descriptor.clone()))
            })
            .collect(),
        supers: classes
            .iter()
            .filter_map(|cf| Some((cf.this_class.clone(), cf.super_class.clone()?)))
            .collect(),
    };

    // Every write but a constructor's own `this.f = v` for a field of its class.
    let mut written: HashSet<FieldKey> = HashSet::new();
    let mut lengths = HashMap::<FieldKey, Option<i32>>::new();
    let mut record_array = |key: &FieldKey, value: &IrExpr| {
        if key.2.starts_with('[') && !crate::shutdown::is_null(value) {
            record_array_length(&mut lengths, key.clone(), allocation_length(value));
        }
    };
    for (key, value) in initializers {
        record_array(key, value);
    }
    for m in lifted_by_class.iter().flatten() {
        let in_ctor = m.method_name == "<init>"
            && native_ctor
                .get(&m.class_name)
                .is_some_and(|d| *d == m.descriptor);
        for b in &m.blocks {
            for s in &b.stmts {
                match s {
                    IrStmt::PutField {
                        receiver,
                        field,
                        value,
                    } => {
                        if let Some(k) =
                            declared.resolve(&field.owner, &field.name, &field.descriptor)
                        {
                            record_array(&k, value);
                            if !(in_ctor
                                && k.0 == m.class_name
                                && matches!(receiver, IrExpr::This(_)))
                            {
                                written.insert(k);
                            }
                        }
                    }
                    IrStmt::PutStatic { field, value } => {
                        if let Some(k) =
                            declared.resolve(&field.owner, &field.name, &field.descriptor)
                        {
                            record_array(&k, value);
                            written.insert(k);
                        }
                    }
                    _ => {}
                }
                for e in stmt_exprs(s) {
                    note_increments(e, &declared, &mut written);
                }
            }
            for e in term_exprs(&b.terminator) {
                note_increments(e, &declared, &mut written);
            }
        }
    }

    let mut facts = FieldFacts::default();
    for cf in classes {
        if cf.access_flags.is_interface() || jni.contains(&cf.this_class) {
            continue;
        }
        let reflected = reflected.contains(&cf.this_class);
        for f in &cf.fields {
            if reflected && f.access_flags.is_static() {
                continue;
            }
            let k = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
            if let Some(Some(length)) = lengths.get(&k) {
                facts.array_lengths.insert(k.clone(), *length);
            }
            if !written.contains(&k) {
                facts.readonly.insert(k);
            }
        }
    }

    for (cf, irs) in classes.iter().zip(lifted_by_class) {
        if cf.access_flags.is_interface() || optional_ctor.contains(&cf.this_class) {
            continue;
        }
        let Some(desc) = native_ctor.get(&cf.this_class) else {
            continue;
        };
        let Some(ir) = irs
            .iter()
            .find(|m| m.method_name == "<init>" && m.descriptor == *desc)
        else {
            continue;
        };
        let own: HashSet<FieldKey> = cf
            .fields
            .iter()
            .filter(|f| !f.access_flags.is_static())
            .map(|f| (cf.this_class.clone(), f.name.clone(), f.descriptor.clone()))
            .collect();
        if own.is_empty() {
            continue;
        }
        facts
            .ctor_assigned
            .extend(assigned_first(ir, &own, &declared));
    }
    facts
}

/// The fields of `own` the constructor `ir` assigns, straight from its entry, before reading
/// them or letting `this` out where other code could read them.
fn assigned_first(
    ir: &IrMethod,
    own: &HashSet<FieldKey>,
    declared: &Declared,
) -> HashSet<FieldKey> {
    let mut assigned = HashSet::new();
    let Some(entry) = ir.blocks.first() else {
        return assigned;
    };
    // The entry runs once, unguarded, at the top of the emitted body.
    let reentered = ir.blocks.iter().any(|b| {
        b.terminator.successors().contains(&entry.id)
            || b.exception_edges
                .iter()
                .any(|e| e.handler_block == entry.id)
    });
    if reentered
        || !entry.exception_edges.is_empty()
        || matches!(
            structure_method(ir).as_slice(),
            [StructuredStmt::Dispatch { .. }]
        )
    {
        return assigned;
    }
    let mut scan = Scan {
        own,
        declared,
        assigned: HashSet::new(),
        early: HashSet::new(),
        escapes: false,
    };
    for s in &entry.stmts {
        let target = match s {
            IrStmt::PutField {
                receiver: IrExpr::This(_),
                field,
                value,
            } => {
                scan.expr(value);
                declared
                    .resolve(&field.owner, &field.name, &field.descriptor)
                    .filter(|k| own.contains(k))
            }
            other => {
                for e in stmt_exprs(other) {
                    scan.expr(e);
                }
                None
            }
        };
        if scan.escapes {
            break;
        }
        if let Some(k) = target
            && !scan.early.contains(&k)
        {
            scan.assigned.insert(k);
        }
    }
    assigned = scan.assigned;
    assigned
}

struct Scan<'a> {
    own: &'a HashSet<FieldKey>,
    declared: &'a Declared,
    assigned: HashSet<FieldKey>,
    /// read before being assigned
    early: HashSet<FieldKey>,
    /// `this` reached code that could read any field
    escapes: bool,
}

impl Scan<'_> {
    fn read(&mut self, field: &lazarus_classfile::MemberRef) {
        if let Some(k) = self
            .declared
            .resolve(&field.owner, &field.name, &field.descriptor)
            && self.own.contains(&k)
            && !self.assigned.contains(&k)
        {
            self.early.insert(k);
        }
    }

    fn expr(&mut self, e: &IrExpr) {
        match e {
            IrExpr::This(_) => self.escapes = true,
            IrExpr::GetField {
                receiver, field, ..
            }
            | IrExpr::PostIncField {
                receiver, field, ..
            } if matches!(receiver.as_ref(), IrExpr::This(_)) => self.read(field),
            // the superclass constructor runs before this class's fields exist
            IrExpr::Invoke {
                kind: InvokeKind::Special,
                method,
                receiver: Some(r),
                args,
                ..
            } if method.name == "<init>" && matches!(r.as_ref(), IrExpr::This(_)) => {
                for a in args {
                    self.expr(a);
                }
            }
            _ => {
                for c in children(e) {
                    self.expr(c);
                }
            }
        }
    }
}

fn note_increments(e: &IrExpr, declared: &Declared, written: &mut HashSet<FieldKey>) {
    match e {
        IrExpr::PostIncField { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            if let Some(k) = declared.resolve(&field.owner, &field.name, &field.descriptor) {
                written.insert(k);
            }
        }
        _ => {}
    }
    for c in children(e) {
        note_increments(c, declared, written);
    }
}

pub(crate) fn children(e: &IrExpr) -> Vec<&IrExpr> {
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => vec![&**lhs, &**rhs],
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        } => vec![&**operand],
        IrExpr::ArrayLoad { array, index, .. } => vec![&**array, &**index],
        IrExpr::Invoke { receiver, args, .. } => receiver
            .iter()
            .map(|r| r.as_ref())
            .chain(args.iter())
            .collect(),
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::StringConcat(args)
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. } => args.iter().collect(),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            let mut v = cond_exprs(cond);
            v.push(&**then_expr);
            v.push(&**else_expr);
            v
        }
        _ => Vec::new(),
    }
}

fn cond_exprs(c: &IrCondition) -> Vec<&IrExpr> {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            vec![lhs, rhs]
        }
        IrCondition::IsNull { expr, .. } => vec![expr],
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            let mut v = cond_exprs(a);
            v.extend(cond_exprs(b));
            v
        }
    }
}

pub(crate) fn stmt_exprs(s: &IrStmt) -> Vec<&IrExpr> {
    match s {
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

pub(crate) fn term_exprs(t: &IrTerminator) -> Vec<&IrExpr> {
    match t {
        IrTerminator::Return(Some(e)) | IrTerminator::Throw(e) => vec![e],
        IrTerminator::Switch { expr, .. } => vec![expr],
        IrTerminator::CondBranch { cond, .. } => cond_exprs(cond),
        _ => Vec::new(),
    }
}
