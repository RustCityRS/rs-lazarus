//! What a field's declaration can say about it: `readonly` when nothing but its declaration (or,
//! for an instance field, its class's constructor) ever writes it, and no default value when
//! every construction assigns it before anything could read it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::Hash;

use lazarus_cfg::{StructuredStmt, structure_method};
use lazarus_classfile::{AccessFlags, ClassFile, MemberRef};
use lazarus_ir::{InvokeKind, IrBlock, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator};

mod fresh;
#[cfg(test)]
mod tests;

/// declaring class, name, descriptor
pub type FieldKey = (String, String, String);

#[derive(Default)]
pub struct FieldFacts {
    /// Fields the generated client can declare readonly. JNI and reflection write through
    /// JVM metadata, independently of this TypeScript-only qualifier.
    pub readonly: HashSet<FieldKey>,
    /// Instance fields the constructor assigns before anything could read them, so their
    /// default value is never seen.
    pub ctor_assigned: HashSet<FieldKey>,
    /// Length shared by every non-null array ever assigned to the field.
    pub array_lengths: HashMap<FieldKey, i32>,
    /// Arrays allocated at declaration whose only null writes occur during terminal teardown.
    pub non_null_until_shutdown: HashSet<FieldKey>,
}

/// Whether a hoisted field initializer is side-effect-free and cannot throw, so it can be
/// dropped when the constructor unconditionally overwrites the field before any read.
pub(crate) fn is_pure_hoisted_init(expr: &IrExpr) -> bool {
    match expr {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_) => true,
        IrExpr::NewArray { length, .. } => {
            matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
        }
        IrExpr::MultiANewArray { dims, .. } => dims
            .iter()
            .all(|d| matches!(d, IrExpr::IntConst(n) if *n >= 0)),
        IrExpr::ArrayInit { elements, .. } => elements.iter().all(is_pure_hoisted_init),
        _ => false,
    }
}

/// Remove hoisted instance field initializers that every constructor path overwrites before
/// anything can observe them.
pub(crate) fn drop_overwritten_field_inits(
    hoisted: &mut HashMap<FieldKey, IrExpr>,
    facts: &FieldFacts,
) {
    hoisted.retain(|k, expr| !(facts.ctor_assigned.contains(k) && is_pure_hoisted_init(expr)));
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
/// runs only when its optional argument is passed). JNI can write fields after construction,
/// even where the declaring constructor supplies their first observable value.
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

    // A finalizer may receive an instance whose constructor threw. Its inherited
    // fields must also have their JVM defaults on that path.
    let finalizers: HashSet<_> = classes
        .iter()
        .filter(|cf| {
            cf.methods
                .iter()
                .any(|m| m.name == "finalize" && m.descriptor == "()V")
        })
        .map(|cf| &cf.this_class)
        .collect();
    let mut may_finalize = HashSet::new();
    if !finalizers.is_empty() {
        for cf in classes {
            let hierarchy =
                std::iter::successors(Some(&cf.this_class), |cls| declared.supers.get(*cls))
                    .take(classes.len() + 1);
            if hierarchy.clone().any(|cls| finalizers.contains(cls)) {
                may_finalize.extend(hierarchy);
            }
        }
    }
    let constructors = fresh::FreshConstructors::new(classes, lifted_by_class);
    for (cf, irs) in classes.iter().zip(lifted_by_class) {
        let native_visible = jni.contains(&cf.this_class);
        if cf.access_flags.is_interface()
            || (native_visible && reflected.contains(&cf.this_class))
            || optional_ctor.contains(&cf.this_class)
            || may_finalize.contains(&cf.this_class)
        {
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
            .filter(|f| !native_visible || !f.access_flags.has(AccessFlags::VOLATILE_OR_BRIDGE))
            .map(|f| (cf.this_class.clone(), f.name.clone(), f.descriptor.clone()))
            .collect();
        if own.is_empty() {
            continue;
        }
        let assigned = assigned_first(ir, &own, &declared, &constructors);
        if native_visible {
            // Only an explicit Java constructor store qualifies a native-visible field
            // for readonly. A field populated entirely by JNI keeps its writable declaration.
            facts
                .readonly
                .extend(assigned.iter().filter(|k| !written.contains(*k)).cloned());
        }
        facts.ctor_assigned.extend(assigned);
    }

    // Ignore pure hoisted instance initializers that the constructor unconditionally overwrites.
    for (key, value) in initializers {
        if !(facts.ctor_assigned.contains(key) && is_pure_hoisted_init(value)) {
            record_array(key, value);
        }
    }
    for cf in classes {
        if cf.access_flags.is_interface() || jni.contains(&cf.this_class) {
            continue;
        }
        for f in &cf.fields {
            let k = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
            if let Some(Some(length)) = lengths.get(&k) {
                facts.array_lengths.insert(k.clone(), *length);
            }
            if !written.contains(&k) {
                facts.readonly.insert(k);
            }
        }
    }
    facts
}

/// Take declaration candidates from unconditional statements in the emitted constructor.
fn assigned_first(
    ir: &IrMethod,
    own: &HashSet<FieldKey>,
    declared: &Declared,
    constructors: &fresh::FreshConstructors<'_>,
) -> HashSet<FieldKey> {
    let structured = structure_method(ir);
    let blocks: HashMap<_, _> = ir.blocks.iter().map(|b| (b.id, b)).collect();
    let mut assigned = HashSet::new();
    for stmt in &structured {
        let StructuredStmt::Ir(IrStmt::PutField {
            receiver: IrExpr::This(_),
            field,
            ..
        }) = stmt
        else {
            continue;
        };
        let Some(target) = declared.resolve(&field.owner, &field.name, &field.descriptor) else {
            continue;
        };
        let before = BeforeAssignment {
            target: &target,
            declared,
            constructors,
        };
        if own.contains(&target) && !assigned.contains(&target) && before.check(ir, &blocks) {
            assigned.insert(target);
        }
    }
    assigned
}

/// Explore only paths where the field still holds its JVM default. Once a store
/// succeeds, that path is finished. A handler can run even if the RHS threw.
struct BeforeAssignment<'a, 'm> {
    target: &'a FieldKey,
    declared: &'a Declared,
    constructors: &'a fresh::FreshConstructors<'m>,
}

impl BeforeAssignment<'_, '_> {
    fn check(&self, ir: &IrMethod, blocks: &HashMap<u32, &IrBlock>) -> bool {
        let mut pending = vec![ir.blocks[0].id];
        let mut seen = HashSet::new();
        let mut found = false;
        'path: while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(block) = blocks.get(&id) else {
                return false;
            };
            pending.extend(block.exception_edges.iter().map(|edge| edge.handler_block));
            for stmt in &block.stmts {
                if let IrStmt::PutField {
                    receiver: IrExpr::This(_),
                    field,
                    value,
                } = stmt
                {
                    if self.is_target(field) {
                        if !self.safe_rhs(value) {
                            return false;
                        }
                        found = true;
                        continue 'path;
                    }
                    if !self.safe_expr(value) {
                        return false;
                    }
                } else if !stmt_exprs(stmt).into_iter().all(|e| self.safe_expr(e)) {
                    return false;
                }
            }
            if matches!(block.terminator, IrTerminator::Return(_))
                || !term_exprs(&block.terminator)
                    .into_iter()
                    .all(|e| self.safe_expr(e))
            {
                return false;
            }
            pending.extend(block.terminator.successors());
        }
        found
    }

    fn is_target(&self, field: &MemberRef) -> bool {
        field.name == self.target.1
            && field.descriptor == self.target.2
            && self
                .declared
                .resolve(&field.owner, &field.name, &field.descriptor)
                .as_ref()
                == Some(self.target)
    }

    fn safe_rhs(&self, value: &IrExpr) -> bool {
        if let IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } = value
            && args.iter().any(|a| matches!(a, IrExpr::This(_)))
        {
            return args
                .iter()
                .all(|a| matches!(a, IrExpr::This(_)) || self.safe_expr(a))
                && self.constructors.can_capture(class, ctor_desc, self.target);
        }
        self.safe_expr(value)
    }

    fn safe_expr(&self, expr: &IrExpr) -> bool {
        match expr {
            // An alias or an unknown call can observe the JVM default.
            IrExpr::This(_) => false,
            IrExpr::GetField {
                receiver, field, ..
            }
            | IrExpr::PostIncField {
                receiver, field, ..
            } => {
                !self.is_target(field)
                    && (matches!(receiver.as_ref(), IrExpr::This(_)) || self.safe_expr(receiver))
            }
            IrExpr::Invoke {
                kind: InvokeKind::Special,
                method,
                receiver: Some(r),
                args,
                ..
            } if method.name == "<init>" && matches!(r.as_ref(), IrExpr::This(_)) => {
                args.iter().all(|a| self.safe_expr(a))
                    && ((method.owner == "java/lang/Object" && method.descriptor == "()V")
                        || self.constructors.can_run_super(
                            &method.owner,
                            &method.descriptor,
                            self.target,
                        ))
            }
            _ => children(expr)
                .into_iter()
                .all(|child| self.safe_expr(child)),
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
