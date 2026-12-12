//! Whole-program, revision-agnostic static-member affinity analysis (and relocation planning).
//!
//! Jagex's obfuscator (4xx–7xx era, including 530) scatters `static` fields and `static` methods
//! out of their original classes into arbitrary host classes, leaving behind telltale bytecode
//! signals:
//! - Host classes that never reference the static outside `<clinit>` or shutdown null-out methods
//! - Static factory/helper methods that exclusively construct or manipulate another class's
//!   instance fields
//! - Static fields exclusively read/written by one other class (especially after its static
//!   methods are reunited with it in a fixpoint loop)
//!
//! This module analyzes deobfuscated IR across the entire JAR without any hardcoded class or
//! revision names and produces a [`StaticAffinityReport`] detailing exact provenance, rules, and
//! confidence for every candidate relocation.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lazarus_classfile::{
    AccessFlags, ClassFile, CodeAttribute, ConstantPool, FieldInfo, MethodInfo, ReturnType,
};
use lazarus_ir::{
    ArrayElemType, ClassHierarchy, DroppedParamsMap, InvokeKind, IrBlock, IrCondition, IrExpr,
    IrMethod, IrStmt, IrTerminator, IrType, MethodKey, StaticFieldKey,
};
use lazarus_mapping::{NameResolver, ResolvedClass, ResolvedMethod};

mod linked_inits;

/// A class's own enum values and singleton constants belong to its initialization domain.
/// Moving these into a shared initializer can expose their default null values to constructors.
pub(super) fn is_own_type_constant(owner: &str, field: &FieldInfo) -> bool {
    field.access_flags.is_static()
        && field.access_flags.is_final()
        && field
            .descriptor
            .strip_prefix('L')
            .and_then(|s| s.strip_suffix(';'))
            == Some(owner)
}

/// Reason a static field or method was assigned to a target class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AffinityRule {
    /// Explicit class/package relocation specified in the user's `.tsv` mapping file.
    MappedTarget,
    /// Static method returns an internal class `T` (or `T[]`) and constructs/manipulates `T`.
    MethodFactory,
    /// Static method exclusively accesses instance fields of one concrete internal class `T`.
    MethodInstanceOwner,
    /// Static method is called exclusively by one class `T` (and not by its host class).
    MethodSingleCaller,
    /// Static method accesses static fields whose resolved owner is uniquely `T`.
    MethodStaticCoOwner,
    /// Static field is only read/written (outside `<clinit>`/nullout) by one class `T`.
    FieldSoleUser,
    /// Static field is never used by its host class, and one class `T` accounts for >=80% of uses
    /// (or is sole writer with >=60% of uses).
    FieldDominantUser,
    /// Unresolved shared foreign static grouped by co-reference modularity clustering into a
    /// cohesive `StaticGroup_*` (or catch-all `Statics`) class.
    ClusteredGlobal,
}

impl AffinityRule {
    pub fn label(self) -> &'static str {
        match self {
            AffinityRule::MappedTarget => "M0:mapped-target",
            AffinityRule::MethodFactory => "M1:factory",
            AffinityRule::MethodInstanceOwner => "M2:instance-owner",
            AffinityRule::MethodSingleCaller => "M3:single-caller",
            AffinityRule::MethodStaticCoOwner => "M4:static-co-owner",
            AffinityRule::FieldSoleUser => "F1:sole-user",
            AffinityRule::FieldDominantUser => "F3:dominant-user",
            AffinityRule::ClusteredGlobal => "C:clustered-global",
        }
    }
}

#[derive(Debug, Clone)]
pub struct StaticRelocation {
    pub is_method: bool,
    pub src_owner: String,
    pub name: String,
    pub descriptor: String,
    pub dst_owner: String,
    pub rule: AffinityRule,
    pub host_has_zero_uses: bool,
}

#[derive(Debug, Clone, Default)]
pub struct StaticAffinityReport {
    pub total_static_methods: usize,
    pub total_static_fields: usize,
    /// Statics that appear locked to their current host class (own instance access / self-use).
    pub locked_methods: usize,
    pub locked_fields: usize,
    /// Statics whose host class has ZERO real uses of them (strong indicator of Jagex scattering).
    pub foreign_host_methods: usize,
    pub foreign_host_fields: usize,
    /// High-confidence relocations recovered by the fixpoint rules.
    pub relocations: Vec<StaticRelocation>,
    /// Statics whose host never uses them, yet multiple classes share them (deleted utility/global).
    pub unresolved_foreign_methods: usize,
    pub unresolved_foreign_fields: usize,
    /// Breakdown of relocations by rule.
    pub counts_by_rule: BTreeMap<AffinityRule, usize>,
    /// Number of fixpoint iterations needed to converge.
    pub iterations: usize,
    /// Classes detected as universal foundation/utility types (high fan-in across the JAR).
    pub universal_types: BTreeSet<String>,
    /// Synthetic `StaticGroup_*` / `Statics` cluster sizes `(obf_name, methods, fields)`.
    pub clusters: Vec<(String, usize, usize)>,
}

impl StaticAffinityReport {
    /// Returns true when the JAR exhibits heavy Jagex-style static scattering (>=50% of static
    /// fields reside in classes whose own code never references them, with >=100 such fields).
    pub fn looks_scattered(&self) -> bool {
        self.foreign_host_fields >= 100 && self.foreign_host_fields * 2 >= self.total_static_fields
    }
}

/// Information extracted once per method body for fast fixpoint iteration.
#[derive(Debug, Default)]
struct MethodUsage {
    /// Static fields read or written by this method.
    static_fields: HashMap<StaticFieldKey, usize>,
    /// Static fields written (`PutStatic`) by this method.
    static_field_writes: HashSet<StaticFieldKey>,
    /// Static methods called by this method.
    static_calls: HashMap<MethodKey, usize>,
    /// Internal classes instantiated (`New`) by this method.
    constructed: HashSet<String>,
    /// Internal classes whose instance fields (`GetField`/`PutField`) are accessed by this method.
    instance_field_owners: HashMap<String, usize>,
    /// Internal classes whose instance methods (`InvokeVirtual`/`InvokeSpecial`) are called.
    instance_method_owners: HashMap<String, usize>,
    /// Internal classes appearing as parameter types or return type.
    return_internal_class: Option<String>,
    param_internal_classes: HashSet<String>,
}

fn internal_class_of_array_elem(
    elem: &ArrayElemType,
    internal: &BTreeSet<String>,
) -> Option<String> {
    match elem {
        ArrayElemType::Ref(cls) if internal.contains(cls) => Some(cls.clone()),
        ArrayElemType::Array(inner) => internal_class_of_array_elem(inner, internal),
        _ => None,
    }
}

fn internal_class_of_ir_type(ty: &IrType, internal: &BTreeSet<String>) -> Option<String> {
    match ty {
        IrType::Ref(cls) if internal.contains(cls) => Some(cls.clone()),
        IrType::Array(elem) => internal_class_of_array_elem(elem, internal),
        _ => None,
    }
}

fn collect_usage_expr(expr: &IrExpr, internal: &BTreeSet<String>, out: &mut MethodUsage) {
    match expr {
        IrExpr::GetStatic { field, .. } => {
            if internal.contains(&field.owner) {
                *out.static_fields
                    .entry((
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    ))
                    .or_default() += 1;
            }
        }
        IrExpr::PostIncStatic { field, .. } => {
            if internal.contains(&field.owner) {
                let key = (
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                );
                *out.static_fields.entry(key.clone()).or_default() += 1;
                out.static_field_writes.insert(key);
            }
        }
        IrExpr::GetField {
            receiver, field, ..
        } => {
            if internal.contains(&field.owner) {
                *out.instance_field_owners
                    .entry(field.owner.clone())
                    .or_default() += 1;
            }
            collect_usage_expr(receiver, internal, out);
        }
        IrExpr::Alloc(class_name) => {
            if internal.contains(class_name) {
                out.constructed.insert(class_name.clone());
            }
        }
        IrExpr::NewObject { class, args, .. } => {
            if internal.contains(class) {
                out.constructed.insert(class.clone());
            }
            for a in args {
                collect_usage_expr(a, internal, out);
            }
        }
        IrExpr::NewExternal { args, .. } => {
            for a in args {
                collect_usage_expr(a, internal, out);
            }
        }
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if internal.contains(&method.owner) {
                match kind {
                    lazarus_ir::InvokeKind::Static => {
                        let key = (
                            method.owner.clone(),
                            method.name.clone(),
                            method.descriptor.clone(),
                        );
                        *out.static_calls.entry(key).or_default() += 1;
                    }
                    _ => {
                        *out.instance_method_owners
                            .entry(method.owner.clone())
                            .or_default() += 1;
                    }
                }
            }
            if let Some(r) = receiver {
                collect_usage_expr(r, internal, out);
            }
            for a in args {
                collect_usage_expr(a, internal, out);
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_usage_expr(lhs, internal, out);
            collect_usage_expr(rhs, internal, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::NewArray {
            length: operand, ..
        } => collect_usage_expr(operand, internal, out),
        IrExpr::CheckCast { expr: operand, .. } | IrExpr::InstanceOf { expr: operand, .. } => {
            collect_usage_expr(operand, internal, out);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_usage_expr(array, internal, out);
            collect_usage_expr(index, internal, out);
        }
        IrExpr::ArrayInit { elements, .. } => {
            for e in elements {
                collect_usage_expr(e, internal, out);
            }
        }
        IrExpr::MultiANewArray { dims, .. } => {
            for d in dims {
                collect_usage_expr(d, internal, out);
            }
        }
        IrExpr::StringConcat(parts) => {
            for p in parts {
                collect_usage_expr(p, internal, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_usage_cond(cond, internal, out);
            collect_usage_expr(then_expr, internal, out);
            collect_usage_expr(else_expr, internal, out);
        }
        IrExpr::PostIncField {
            receiver, field, ..
        } => {
            if internal.contains(&field.owner) {
                *out.instance_field_owners
                    .entry(field.owner.clone())
                    .or_default() += 1;
            }
            collect_usage_expr(receiver, internal, out);
        }
        IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::Null
        | IrExpr::This(_)
        | IrExpr::Local(..)
        | IrExpr::Temp(..)
        | IrExpr::StackReg(..)
        | IrExpr::PostIncLocal { .. } => {}
    }
}

fn collect_usage_cond(cond: &IrCondition, internal: &BTreeSet<String>, out: &mut MethodUsage) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_usage_expr(lhs, internal, out);
            collect_usage_expr(rhs, internal, out);
        }
        IrCondition::IsNull { expr, .. } => {
            collect_usage_expr(expr, internal, out);
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_usage_cond(a, internal, out);
            collect_usage_cond(b, internal, out);
        }
    }
}

fn collect_usage_method(ir: &IrMethod, internal: &BTreeSet<String>) -> MethodUsage {
    let mut out = MethodUsage::default();
    if let Some(cls) = ir.return_type.referenced_class()
        && internal.contains(cls)
    {
        out.return_internal_class = Some(cls.to_string());
    }
    for p in &ir.params {
        if let Some(cls) = internal_class_of_ir_type(&p.ir_type, internal) {
            out.param_internal_classes.insert(cls);
        }
    }
    for b in &ir.blocks {
        for s in &b.stmts {
            match s {
                IrStmt::PutStatic { field, value } => {
                    if internal.contains(&field.owner) {
                        let key = (
                            field.owner.clone(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        );
                        *out.static_fields.entry(key.clone()).or_default() += 1;
                        out.static_field_writes.insert(key);
                    }
                    collect_usage_expr(value, internal, &mut out);
                }
                IrStmt::PutField {
                    receiver,
                    field,
                    value,
                } => {
                    if internal.contains(&field.owner) {
                        *out.instance_field_owners
                            .entry(field.owner.clone())
                            .or_default() += 1;
                    }
                    collect_usage_expr(receiver, internal, &mut out);
                    collect_usage_expr(value, internal, &mut out);
                }
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::Expr(value)
                | IrStmt::MonitorEnter(value)
                | IrStmt::MonitorExit(value) => {
                    collect_usage_expr(value, internal, &mut out);
                }
                IrStmt::ArrayStore {
                    array,
                    index,
                    value,
                    ..
                } => {
                    collect_usage_expr(array, internal, &mut out);
                    collect_usage_expr(index, internal, &mut out);
                    collect_usage_expr(value, internal, &mut out);
                }
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => {
                collect_usage_cond(cond, internal, &mut out);
            }
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => {
                collect_usage_expr(expr, internal, &mut out);
            }
            _ => {}
        }
    }
    out
}

/// A static method the JVM or Jagex's loader calls by name on the class it is declared in: `main`,
/// `providesignlink(Signlink)` (503-610) and `provideLoaderApplet(Applet)`, which the signed loader
/// calls before `init` and the generated boot does too.
fn called_by_name(m: &MethodInfo) -> bool {
    matches!(m.name.as_str(), "main" | "providesignlink")
        || (m.name == "provideLoaderApplet" && m.descriptor == "(Ljava/applet/Applet;)V")
}

fn is_shutdown_nullout_method(ir: &IrMethod) -> bool {
    ir.is_static
        && ir.method_name != "<clinit>"
        && ir.blocks.len() == 1
        && matches!(ir.blocks[0].terminator, IrTerminator::Return(None))
        && !ir.blocks[0].stmts.is_empty()
        && ir.blocks[0].stmts.iter().all(|s| {
            matches!(
                s,
                IrStmt::PutStatic {
                    value: IrExpr::Null,
                    ..
                }
            )
        })
}

/// Analyzes static-member affinity across all classes in a JAR using deobfuscated IR.
///
/// This is a pure read-only analysis that computes high-confidence relocations via an iterative
/// fixpoint without mutating the IR or classfiles.
pub fn analyze_static_affinity(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    resolver: &NameResolver,
    hierarchy: &ClassHierarchy,
    internal_classes: &BTreeSet<String>,
) -> StaticAffinityReport {
    let mut report = StaticAffinityReport::default();

    let mut class_is_interface: HashSet<String> = HashSet::new();
    let mut class_is_pure_static: HashSet<String> = HashSet::new();
    let mut class_is_applet_or_entry: HashSet<String> = HashSet::new();
    let mut declared_static_fields: HashSet<StaticFieldKey> = HashSet::new();
    let mut own_type_constants: HashSet<StaticFieldKey> = HashSet::new();
    let mut declared_static_methods: HashSet<MethodKey> = HashSet::new();

    for cf in classes {
        if cf.access_flags.is_interface() {
            class_is_interface.insert(cf.this_class.clone());
        }
        let has_instance_field = cf.fields.iter().any(|f| !f.access_flags.is_static());
        let has_instance_method = cf
            .methods
            .iter()
            .any(|m| !m.access_flags.is_static() && m.name != "<init>");
        if !cf.access_flags.is_interface() && !has_instance_field && !has_instance_method {
            class_is_pure_static.insert(cf.this_class.clone());
        }
        // Detect Applet subclasses / main entry classes (natural home for client globals).
        let mut cur = cf.super_class.as_deref();
        while let Some(sup) = cur {
            if sup == "java/applet/Applet" || sup == "javax/swing/JApplet" {
                class_is_applet_or_entry.insert(cf.this_class.clone());
                break;
            }
            cur = hierarchy.superclass(sup);
        }
        for f in &cf.fields {
            if f.access_flags.is_static() {
                let key = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
                if is_own_type_constant(&cf.this_class, f) {
                    own_type_constants.insert(key.clone());
                }
                declared_static_fields.insert(key);
            }
        }
        for m in &cf.methods {
            // A native method is bound by its declaring class and name (`Java_<class>_<name>`),
            // so it never moves; neither does one a launcher calls by name.
            if m.access_flags.is_static()
                && !m.access_flags.is_native()
                && m.name != "<clinit>"
                && !called_by_name(m)
            {
                declared_static_methods.insert((
                    cf.this_class.clone(),
                    m.name.clone(),
                    m.descriptor.clone(),
                ));
            }
        }
    }

    report.total_static_fields = declared_static_fields.len();
    report.total_static_methods = declared_static_methods.len();

    // 1. Collect per-method usage & identify shutdown nullout methods.
    let mut usage_by_method: HashMap<MethodKey, MethodUsage> = HashMap::new();
    let mut nullout_methods: HashSet<MethodKey> = HashSet::new();
    // Track how many distinct classes access instance fields/methods of each internal class
    // to automatically detect universal foundation/utility types (Node, Packet, JagString, etc.).
    let mut instance_user_classes: HashMap<String, HashSet<String>> = HashMap::new();

    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            let mkey = (
                cf.this_class.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            if is_shutdown_nullout_method(ir) {
                nullout_methods.insert(mkey.clone());
            }
            let u = collect_usage_method(ir, internal_classes);
            for owner in u
                .instance_field_owners
                .keys()
                .chain(u.instance_method_owners.keys())
            {
                if owner != &cf.this_class {
                    instance_user_classes
                        .entry(owner.clone())
                        .or_default()
                        .insert(cf.this_class.clone());
                }
            }
            usage_by_method.insert(mkey, u);
        }
    }

    // Any internal class whose instances are manipulated by >= 15% of all classes (min 15) is a
    // universal foundation/data-structure type (e.g. Node, SubNode, Packet, JagString, LinkedList).
    let universal_threshold = (classes.len() / 7).max(15);
    let universal_types: BTreeSet<String> = instance_user_classes
        .iter()
        .filter(|(_, users)| users.len() >= universal_threshold)
        .map(|(cls, _)| cls.clone())
        .collect();
    report.universal_types = universal_types.clone();

    // 2. Determine locked statics (already genuinely owned by their host class).
    let mut locked_fields: HashSet<StaticFieldKey> = HashSet::new();
    let mut locked_methods: HashSet<MethodKey> = HashSet::new();

    // Lock all statics on interfaces, on unobfuscated packaged classes (`sign/signlink`, and the
    // native libraries' `jaclib/`, `jaggl/`, `jagdx/`, `jagtheora/` classes, whose names are the
    // contract with their native code), or members explicitly placed by the mapping file.
    for fk in &declared_static_fields {
        let pinned_by_mapping = resolver
            .fields
            .get(fk)
            .is_some_and(|rf| rf.target_class.is_some());
        if class_is_interface.contains(&fk.0) || fk.0.contains('/') || pinned_by_mapping {
            locked_fields.insert(fk.clone());
        }
    }
    for mk in &declared_static_methods {
        let pinned_by_mapping = resolver
            .methods
            .get(mk)
            .is_some_and(|rm| rm.target_class.is_some());
        if class_is_interface.contains(&mk.0)
            || mk.0.contains('/')
            || nullout_methods.contains(mk)
            || pinned_by_mapping
        {
            locked_methods.insert(mk.clone());
        }
    }

    // Lock fields touched by host's own instance methods / constructors.
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            if !ir.is_static {
                let mkey = (
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                );
                if let Some(u) = usage_by_method.get(&mkey) {
                    for fk in u.static_fields.keys() {
                        if fk.0 == cf.this_class && declared_static_fields.contains(fk) {
                            locked_fields.insert(fk.clone());
                        }
                    }
                    for mk in u.static_calls.keys() {
                        if mk.0 == cf.this_class && declared_static_methods.contains(mk) {
                            locked_methods.insert(mk.clone());
                        }
                    }
                }
            }
        }
    }

    // Lock static methods that construct, return, accept, or access instance members of their own host.
    // Also lock cohesive pure-static classes (0 instance fields/methods, like `GlRenderer`, `WordFilter`,
    // `InputTracking`) whose static methods operate on their own class's static fields/methods.
    for mk in &declared_static_methods {
        if locked_methods.contains(mk) {
            continue;
        }
        if let Some(u) = usage_by_method.get(mk) {
            let host = &mk.0;
            let self_instance_affinity = u.constructed.contains(host)
                || u.instance_field_owners.contains_key(host)
                || u.instance_method_owners.contains_key(host)
                || u.return_internal_class.as_deref() == Some(host.as_str())
                || u.param_internal_classes.contains(host);
            let self_pure_static_cohesion = class_is_pure_static.contains(host)
                && (u.static_fields.keys().any(|fk| &fk.0 == host)
                    || u.static_calls
                        .keys()
                        .any(|callee| callee != mk && &callee.0 == host));
            if self_instance_affinity || self_pure_static_cohesion {
                locked_methods.insert(mk.clone());
            }
        }
    }
    // Lock static fields on cohesive pure-static classes that are accessed by their own locked methods
    // (or have no other host-level reason to move, e.g. constant tables like `Skill` / `Protocol`).
    for mk in &locked_methods {
        if class_is_pure_static.contains(&mk.0)
            && let Some(u) = usage_by_method.get(mk)
        {
            for fk in u.static_fields.keys() {
                if fk.0 == mk.0 && declared_static_fields.contains(fk) {
                    locked_fields.insert(fk.clone());
                }
            }
        }
    }

    // Track initial "host has zero real uses" metric (before relocation!).
    let mut initial_field_host_uses: HashSet<StaticFieldKey> = HashSet::new();
    let mut initial_method_host_uses: HashSet<MethodKey> = HashSet::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            let mkey = (
                cf.this_class.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            if ir.method_name == "<clinit>" || nullout_methods.contains(&mkey) {
                continue;
            }
            if let Some(u) = usage_by_method.get(&mkey) {
                for fk in u.static_fields.keys() {
                    if fk.0 == cf.this_class && !ir.is_static {
                        initial_field_host_uses.insert(fk.clone());
                    }
                    // Also count host static methods ONLY if that host static method is itself locked
                    // (otherwise two scattered statics in the same random class falsely anchor each other!).
                    if fk.0 == cf.this_class && locked_methods.contains(&mkey) {
                        initial_field_host_uses.insert(fk.clone());
                    }
                }
                for mk in u.static_calls.keys() {
                    if mk.0 == cf.this_class && (!ir.is_static || locked_methods.contains(&mkey)) {
                        initial_method_host_uses.insert(mk.clone());
                    }
                }
            }
        }
    }

    // Current owner map (starts as original host class, updated as fixpoint converges).
    let mut method_owner: HashMap<MethodKey, String> = declared_static_methods
        .iter()
        .map(|mk| (mk.clone(), mk.0.clone()))
        .collect();
    let mut field_owner: HashMap<StaticFieldKey, String> = declared_static_fields
        .iter()
        .map(|fk| (fk.clone(), fk.0.clone()))
        .collect();
    let mut method_rule: HashMap<MethodKey, AffinityRule> = HashMap::new();
    let mut field_rule: HashMap<StaticFieldKey, AffinityRule> = HashMap::new();

    // Helper: pick concrete (non-universal, or universal only if sole) target from an owner set.
    let filter_non_universal = |owners: &HashMap<String, usize>| -> Vec<(String, usize)> {
        let non_univ: Vec<(String, usize)> = owners
            .iter()
            .filter(|(c, _)| !universal_types.contains(*c) && !class_is_interface.contains(*c))
            .map(|(c, &n)| (c.clone(), n))
            .collect();
        if !non_univ.is_empty() {
            non_univ
        } else {
            owners
                .iter()
                .filter(|(c, _)| !class_is_interface.contains(*c))
                .map(|(c, &n)| (c.clone(), n))
                .collect()
        }
    };

    // 3. Pass 1 (intrinsic method rules M1 & M2 -- don't depend on other relocations).
    for mk in &declared_static_methods {
        if locked_methods.contains(mk) {
            continue;
        }
        let Some(u) = usage_by_method.get(mk) else {
            continue;
        };
        // Rule M1: Factory -- returns internal non-interface class T, and constructs T (or a subclass
        // of T) or manipulates T's instance members.
        if let Some(ret) = &u.return_internal_class
            && ret != &mk.0
            && !class_is_interface.contains(ret)
            && !universal_types.contains(ret)
            && (u.constructed.contains(ret)
                || u.constructed.iter().any(|c| hierarchy.is_subclass(c, ret))
                || u.instance_field_owners.contains_key(ret)
                || u.instance_method_owners.contains_key(ret))
        {
            method_owner.insert(mk.clone(), ret.clone());
            method_rule.insert(mk.clone(), AffinityRule::MethodFactory);
            continue;
        }

        // Rule M2: Exclusive instance-field owner -- accesses instance fields of one concrete class T.
        let mut field_owners = filter_non_universal(&u.instance_field_owners);
        // Collapse superclass into subclass if both appear (e.g. SubNode + ObjType -> ObjType).
        if field_owners.len() > 1 {
            let names: HashSet<String> = field_owners.iter().map(|(c, _)| c.clone()).collect();
            field_owners.retain(|(c, _)| {
                !names
                    .iter()
                    .any(|other| other != c && hierarchy.is_subclass(other, c))
            });
        }
        if field_owners.len() == 1 {
            let target = &field_owners[0].0;
            if target != &mk.0 {
                method_owner.insert(mk.clone(), target.clone());
                method_rule.insert(mk.clone(), AffinityRule::MethodInstanceOwner);
            }
        }
    }

    // 4. Iterative fixpoint for relational rules (F1, F3, M3, M4).
    let mut iterations = 0usize;
    loop {
        iterations += 1;
        let mut changed = false;

        // Recompute real users of every static field & callers of every static method under current owners.
        let mut field_users: HashMap<StaticFieldKey, HashMap<String, usize>> = HashMap::new();
        let mut field_writers: HashMap<StaticFieldKey, HashSet<String>> = HashMap::new();
        let mut method_callers: HashMap<MethodKey, HashMap<String, usize>> = HashMap::new();

        for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
            for ir in irs {
                let mkey = (
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                );
                if ir.method_name == "<clinit>" || nullout_methods.contains(&mkey) {
                    continue;
                }
                let eff_owner = if ir.is_static {
                    method_owner
                        .get(&mkey)
                        .cloned()
                        .unwrap_or_else(|| cf.this_class.clone())
                } else {
                    cf.this_class.clone()
                };
                let Some(u) = usage_by_method.get(&mkey) else {
                    continue;
                };
                for (fk, &cnt) in &u.static_fields {
                    if declared_static_fields.contains(fk) {
                        *field_users
                            .entry(fk.clone())
                            .or_default()
                            .entry(eff_owner.clone())
                            .or_default() += cnt;
                    }
                }
                for fk in &u.static_field_writes {
                    if declared_static_fields.contains(fk) {
                        field_writers
                            .entry(fk.clone())
                            .or_default()
                            .insert(eff_owner.clone());
                    }
                }
                for (callee, &cnt) in &u.static_calls {
                    if callee != &mkey && declared_static_methods.contains(callee) {
                        *method_callers
                            .entry(callee.clone())
                            .or_default()
                            .entry(eff_owner.clone())
                            .or_default() += cnt;
                    }
                }
            }
        }

        // Apply Field Rules F1 & F3
        for fk in &declared_static_fields {
            if locked_fields.contains(fk) || own_type_constants.contains(fk) {
                continue;
            }
            let Some(users) = field_users.get(fk) else {
                continue;
            };
            if users.is_empty() {
                continue;
            }
            let cur_owner = field_owner.get(fk).unwrap();
            let host = &fk.0;

            // Rule F1: Sole user class
            if users.len() == 1 {
                let sole = users.keys().next().unwrap();
                if sole != cur_owner && !class_is_interface.contains(sole) {
                    field_owner.insert(fk.clone(), sole.clone());
                    field_rule.insert(fk.clone(), AffinityRule::FieldSoleUser);
                    changed = true;
                }
                continue;
            }

            // Rule F3: Host has ZERO real uses, and one class dominates (>=80% of uses, or sole writer with >=60%).
            if !users.contains_key(host) {
                let total: usize = users.values().sum();
                if let Some((top_cls, &top_cnt)) = users.iter().max_by_key(|(_, v)| *v) {
                    let writers = field_writers.get(fk);
                    let is_sole_writer =
                        writers.is_some_and(|w| w.len() == 1 && w.contains(top_cls));
                    let dominates = (top_cnt * 100 >= total * 80)
                        || (is_sole_writer && top_cnt * 100 >= total * 60);
                    if dominates && top_cls != cur_owner && !class_is_interface.contains(top_cls) {
                        field_owner.insert(fk.clone(), top_cls.clone());
                        field_rule.insert(fk.clone(), AffinityRule::FieldDominantUser);
                        changed = true;
                    }
                }
            }
        }

        // Apply Method Rules M3 & M4 (only for methods not already assigned by stronger M1/M2)
        for mk in &declared_static_methods {
            if locked_methods.contains(mk) {
                continue;
            }
            if matches!(
                method_rule.get(mk),
                Some(AffinityRule::MethodFactory | AffinityRule::MethodInstanceOwner)
            ) {
                continue;
            }
            let cur_owner = method_owner.get(mk).unwrap();
            let host = &mk.0;

            // Rule M4: Static field co-owner -- all static fields touched by M have converged to one owner T != host.
            if let Some(u) = usage_by_method.get(mk)
                && !u.static_fields.is_empty()
            {
                let mut f_owners: HashSet<&str> = HashSet::new();
                for fk in u.static_fields.keys() {
                    if let Some(o) = field_owner.get(fk) {
                        f_owners.insert(o.as_str());
                    }
                }
                if f_owners.len() == 1 {
                    let only = *f_owners.iter().next().unwrap();
                    if only != host && only != cur_owner && !class_is_interface.contains(only) {
                        method_owner.insert(mk.clone(), only.to_string());
                        method_rule.insert(mk.clone(), AffinityRule::MethodStaticCoOwner);
                        changed = true;
                        continue;
                    }
                }
            }

            // Rule M3: Single caller -- called exclusively from one class T != host,
            // and does NOT touch its own host class's static fields (prevents pulling cohesive helpers
            // out of dedicated utility/renderer classes).
            let touches_own_static_fields = usage_by_method
                .get(mk)
                .is_some_and(|u| u.static_fields.keys().any(|fk| &fk.0 == host));
            if !touches_own_static_fields
                && let Some(callers) = method_callers.get(mk)
                && callers.len() == 1
            {
                let sole = callers.keys().next().unwrap();
                if sole != host && sole != cur_owner && !class_is_interface.contains(sole) {
                    method_owner.insert(mk.clone(), sole.clone());
                    method_rule.insert(mk.clone(), AffinityRule::MethodSingleCaller);
                    changed = true;
                }
            }
        }

        if !changed || iterations >= 20 {
            break;
        }
    }

    report.iterations = iterations;
    report.locked_fields = locked_fields.union(&own_type_constants).count();
    report.locked_methods = locked_methods.len();

    // 5. Graph-cluster unresolved shared foreign statics into cohesive `StaticGroup_*` classes
    //    (with tiny/isolated singletons merged into catch-all `$Statics`).
    //    Note: count `foreign_host_*` and `unresolved_foreign_*` BEFORE clustering so metrics
    //    clearly report how many statics were resolved by affinity vs. clustered.
    let mut unresolved_methods: Vec<MethodKey> = Vec::new();
    let mut unresolved_fields: Vec<StaticFieldKey> = Vec::new();
    for mk in &declared_static_methods {
        let host_zero = !locked_methods.contains(mk) && !initial_method_host_uses.contains(mk);
        if host_zero {
            report.foreign_host_methods += 1;
            if &method_owner[mk] == &mk.0 {
                report.unresolved_foreign_methods += 1;
                unresolved_methods.push(mk.clone());
            }
        }
    }
    for fk in &declared_static_fields {
        let host_zero = !locked_fields.contains(fk) && !initial_field_host_uses.contains(fk);
        if host_zero {
            report.foreign_host_fields += 1;
            // Host-use statistics detect scattering across the jar. A singleton may have
            // only foreign readers while its initialization must still stay on its class.
            if &field_owner[fk] == &fk.0 && !own_type_constants.contains(fk) {
                report.unresolved_foreign_fields += 1;
                unresolved_fields.push(fk.clone());
            }
        }
    }
    unresolved_methods.sort();
    unresolved_fields.sort();

    if report.looks_scattered() && (!unresolved_methods.is_empty() || !unresolved_fields.is_empty())
    {
        let cluster_assignments = cluster_unresolved_statics(
            &unresolved_methods,
            &unresolved_fields,
            &usage_by_method,
            &nullout_methods,
        );
        let mut cluster_counts: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        for (mk, dst) in cluster_assignments.methods {
            cluster_counts.entry(dst.clone()).or_default().0 += 1;
            method_owner.insert(mk.clone(), dst);
            method_rule.insert(mk, AffinityRule::ClusteredGlobal);
        }
        for (fk, dst) in cluster_assignments.fields {
            cluster_counts.entry(dst.clone()).or_default().1 += 1;
            field_owner.insert(fk.clone(), dst);
            field_rule.insert(fk, AffinityRule::ClusteredGlobal);
        }
        let mut clusters: Vec<(String, usize, usize)> = cluster_counts
            .into_iter()
            .map(|(k, (m, f))| (k, m, f))
            .collect();
        clusters.sort_by(|a, b| (b.1 + b.2).cmp(&(a.1 + a.2)).then_with(|| a.0.cmp(&b.0)));
        report.clusters = clusters;
    }

    // Collect final sorted relocations.
    for mk in &declared_static_methods {
        let host_zero = !locked_methods.contains(mk) && !initial_method_host_uses.contains(mk);
        let dst = &method_owner[mk];
        if dst != &mk.0 {
            let rule = method_rule[mk];
            *report.counts_by_rule.entry(rule).or_default() += 1;
            report.relocations.push(StaticRelocation {
                is_method: true,
                src_owner: mk.0.clone(),
                name: mk.1.clone(),
                descriptor: mk.2.clone(),
                dst_owner: dst.clone(),
                rule,
                host_has_zero_uses: host_zero,
            });
        }
    }

    for fk in &declared_static_fields {
        let host_zero = !locked_fields.contains(fk) && !initial_field_host_uses.contains(fk);
        let dst = &field_owner[fk];
        if dst != &fk.0 {
            let rule = field_rule[fk];
            *report.counts_by_rule.entry(rule).or_default() += 1;
            report.relocations.push(StaticRelocation {
                is_method: false,
                src_owner: fk.0.clone(),
                name: fk.1.clone(),
                descriptor: fk.2.clone(),
                dst_owner: dst.clone(),
                rule,
                host_has_zero_uses: host_zero,
            });
        }
    }

    // A total order: the relocations were collected from hash sets, and overloads share a name.
    report.relocations.sort_by(|a, b| {
        a.dst_owner
            .cmp(&b.dst_owner)
            .then_with(|| a.is_method.cmp(&b.is_method))
            .then_with(|| a.src_owner.cmp(&b.src_owner))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.descriptor.cmp(&b.descriptor))
    });

    report
}

struct ClusterAssignments {
    methods: Vec<(MethodKey, String)>,
    fields: Vec<(StaticFieldKey, String)>,
}

/// Deterministic Louvain modularity clustering over the co-reference graph of unresolved shared
/// foreign statics. Produces cohesive `$StaticGroup_1`..`$StaticGroup_K` classes for subsystems
/// with >= 8 members and merges tiny/isolated components into `$Statics`.
fn cluster_unresolved_statics(
    methods: &[MethodKey],
    fields: &[StaticFieldKey],
    usage_by_method: &HashMap<MethodKey, MethodUsage>,
    nullout_methods: &HashSet<MethodKey>,
) -> ClusterAssignments {
    const STATICS_OBF: &str = "$Statics";
    const MIN_CLUSTER_SIZE: usize = 8;
    const RESOLUTION_GAMMA: f64 = 1.5;

    let m_count = methods.len();
    let total_nodes = m_count + fields.len();
    if total_nodes == 0 {
        return ClusterAssignments {
            methods: Vec::new(),
            fields: Vec::new(),
        };
    }

    let method_idx: HashMap<&MethodKey, usize> =
        methods.iter().enumerate().map(|(i, k)| (k, i)).collect();
    let field_idx: HashMap<&StaticFieldKey, usize> = fields
        .iter()
        .enumerate()
        .map(|(i, k)| (k, m_count + i))
        .collect();

    let mut adj: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); total_nodes];
    let add_edge = |adj: &mut [BTreeMap<usize, f64>], u: usize, v: usize, w: f64| {
        if u == v || w <= 0.0 {
            return;
        }
        *adj[u].entry(v).or_insert(0.0) += w;
        *adj[v].entry(u).or_insert(0.0) += w;
    };

    // 1. Direct edges from unresolved static methods -> unresolved static fields & calls.
    for (mi, mk) in methods.iter().enumerate() {
        let Some(u) = usage_by_method.get(mk) else {
            continue;
        };
        for (fk, &cnt) in &u.static_fields {
            if let Some(&fi) = field_idx.get(fk) {
                add_edge(&mut adj, mi, fi, 4.0 * (cnt.min(4) as f64));
            }
        }
        for (callee, &cnt) in &u.static_calls {
            if let Some(&cj) = method_idx.get(callee) {
                add_edge(&mut adj, mi, cj, 3.0 * (cnt.min(4) as f64));
            }
        }
    }

    // 2. Co-occurrence in every method across the JAR (excluding giant mega-methods) + small
    //    shutdown nullout methods (which often clear all statics from one original class).
    for (mkey, u) in usage_by_method {
        if mkey.1 == "<clinit>" {
            continue;
        }
        let mut nodes: Vec<usize> = Vec::new();
        for fk in u.static_fields.keys() {
            if let Some(&fi) = field_idx.get(fk) {
                nodes.push(fi);
            }
        }
        for callee in u.static_calls.keys() {
            if let Some(&mi) = method_idx.get(callee) {
                nodes.push(mi);
            }
        }
        nodes.sort_unstable();
        nodes.dedup();
        let k = nodes.len();
        if k < 2 {
            continue;
        }
        if nullout_methods.contains(mkey) {
            if k <= 32 {
                let w = 2.5 / ((k - 1) as f64);
                for a in 0..k {
                    for b in (a + 1)..k {
                        add_edge(&mut adj, nodes[a], nodes[b], w);
                    }
                }
            }
        } else if k <= 24 {
            let w = 1.0 / ((k - 1) as f64);
            for a in 0..k {
                for b in (a + 1)..k {
                    add_edge(&mut adj, nodes[a], nodes[b], w);
                }
            }
        }
    }

    // 3. Run deterministic two-level Louvain modularity optimization.
    let communities = louvain_cluster(&adj, RESOLUTION_GAMMA);

    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (node, &comm) in communities.iter().enumerate() {
        groups.entry(comm).or_default().push(node);
    }

    let mut named_groups: Vec<Vec<usize>> = Vec::new();
    let mut catchall: Vec<usize> = Vec::new();
    for (_, members) in groups {
        if members.len() >= MIN_CLUSTER_SIZE {
            named_groups.push(members);
        } else {
            catchall.extend(members);
        }
    }
    // Sort cohesive groups largest-first (tie-break by smallest node index for 100% determinism).
    named_groups.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a[0].cmp(&b[0])));

    let mut node_target: Vec<String> = vec![STATICS_OBF.to_string(); total_nodes];
    for (idx, members) in named_groups.into_iter().enumerate() {
        let name = format!("$StaticGroup_{}", idx + 1);
        for n in members {
            node_target[n] = name.clone();
        }
    }
    for n in catchall {
        node_target[n] = STATICS_OBF.to_string();
    }

    let mut out_methods = Vec::with_capacity(m_count);
    for (i, mk) in methods.iter().enumerate() {
        out_methods.push((mk.clone(), node_target[i].clone()));
    }
    let mut out_fields = Vec::with_capacity(fields.len());
    for (i, fk) in fields.iter().enumerate() {
        out_fields.push((fk.clone(), node_target[m_count + i].clone()));
    }
    ClusterAssignments {
        methods: out_methods,
        fields: out_fields,
    }
}

fn louvain_one_level(adj: &[BTreeMap<usize, f64>], gamma: f64) -> Vec<usize> {
    let n = adj.len();
    let mut deg = vec![0.0f64; n];
    let mut two_m = 0.0f64;
    for (u, nbrs) in adj.iter().enumerate() {
        let d: f64 = nbrs.values().sum();
        deg[u] = d;
        two_m += d;
    }
    if two_m <= 1e-12 {
        return (0..n).collect();
    }
    let mut comm: Vec<usize> = (0..n).collect();
    let mut comm_tot: Vec<f64> = deg.clone();

    for _pass in 0..25 {
        let mut moved = false;
        for u in 0..n {
            if deg[u] <= 0.0 {
                continue;
            }
            let c_old = comm[u];
            let k_u = deg[u];
            comm_tot[c_old] -= k_u;

            let mut w_to_comm: BTreeMap<usize, f64> = BTreeMap::new();
            for (&v, &w) in &adj[u] {
                if v != u {
                    *w_to_comm.entry(comm[v]).or_insert(0.0) += w;
                }
            }
            let w_old = w_to_comm.get(&c_old).copied().unwrap_or(0.0);
            let mut best_c = c_old;
            let mut best_gain = 0.0f64;
            for (&c_cand, &w_cand) in &w_to_comm {
                if c_cand == c_old {
                    continue;
                }
                let gain =
                    (w_cand - w_old) - gamma * k_u * (comm_tot[c_cand] - comm_tot[c_old]) / two_m;
                if gain > best_gain + 1e-12 {
                    best_gain = gain;
                    best_c = c_cand;
                }
            }
            comm[u] = best_c;
            comm_tot[best_c] += k_u;
            if best_c != c_old {
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }

    // Renumber communities compactly 0..K
    let mut remap: BTreeMap<usize, usize> = BTreeMap::new();
    for c in &mut comm {
        let next = remap.len();
        *c = *remap.entry(*c).or_insert(next);
    }
    comm
}

fn louvain_cluster(adj: &[BTreeMap<usize, f64>], gamma: f64) -> Vec<usize> {
    let n = adj.len();
    let mut mapping = louvain_one_level(adj, gamma);
    let mut cur_adj = adj.to_vec();

    for _level in 0..4 {
        let num_comms = mapping.iter().copied().max().map_or(0, |m| m + 1);
        if num_comms >= cur_adj.len() || num_comms <= 1 {
            break;
        }
        // Build coarsened super-graph (preserving self-loops for accurate degree totals).
        let mut super_adj: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); num_comms];
        for (u, nbrs) in cur_adj.iter().enumerate() {
            let cu = mapping[u];
            for (&v, &w) in nbrs {
                let cv = mapping[v];
                *super_adj[cu].entry(cv).or_insert(0.0) += w;
            }
        }
        let next_level = louvain_one_level(&super_adj, gamma);
        let next_comms = next_level.iter().copied().max().map_or(0, |m| m + 1);
        if next_comms >= num_comms {
            break;
        }
        for c in &mut mapping {
            *c = next_level[*c];
        }
        cur_adj = super_adj;
    }

    debug_assert_eq!(mapping.len(), n);
    mapping
}

/// Builds an explicit relocation report from any `field` / `method` entries in `resolver` that
/// specify a `target_class` in the mapping file (e.g. `pkg/TargetClass.memberName` or the `target`
/// column). Runs unconditionally across all revisions (even when automatic unscrambling is disabled
/// or not triggered) and automatically creates new synthetic classes/packages when the target path
/// does not match an existing class in the JAR.
pub fn build_mapped_relocations(
    classes: &[ClassFile],
    resolver: &NameResolver,
) -> StaticAffinityReport {
    let mut report = StaticAffinityReport::default();

    let mut by_mapped_path: HashMap<&str, &str> = HashMap::new();
    let mut by_obf: HashSet<&str> = HashSet::new();
    let mut by_ts_name: HashMap<&str, Vec<&str>> = HashMap::new();
    for (obf, rc) in &resolver.classes {
        by_mapped_path.insert(rc.mapped_path.as_str(), obf.as_str());
        by_obf.insert(obf.as_str());
        by_ts_name
            .entry(rc.ts_name.as_str())
            .or_default()
            .push(obf.as_str());
    }

    let resolve_target = |raw_target: &str| -> String {
        if let Some(&obf) = by_mapped_path.get(raw_target) {
            return obf.to_string();
        }
        if by_obf.contains(raw_target) {
            return raw_target.to_string();
        }
        if !raw_target.contains('/')
            && let Some(matches) = by_ts_name.get(raw_target)
            && matches.len() == 1
        {
            return matches[0].to_string();
        }
        // Target path doesn't exist yet -> create a brand-new synthetic class at this package path!
        format!("${raw_target}")
    };

    for cf in classes {
        for f in &cf.fields {
            if !f.access_flags.is_static() {
                continue;
            }
            let fk = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
            let Some(rf) = resolver.fields.get(&fk) else {
                continue;
            };
            let Some(target) = rf.target_class.as_deref() else {
                continue;
            };
            let dst_owner = resolve_target(target);
            if dst_owner == cf.this_class {
                continue;
            }
            report.relocations.push(StaticRelocation {
                is_method: false,
                src_owner: cf.this_class.clone(),
                name: f.name.clone(),
                descriptor: f.descriptor.clone(),
                dst_owner,
                rule: AffinityRule::MappedTarget,
                host_has_zero_uses: false,
            });
            *report
                .counts_by_rule
                .entry(AffinityRule::MappedTarget)
                .or_default() += 1;
        }
        for m in &cf.methods {
            if !m.access_flags.is_static() {
                continue;
            }
            let mk = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
            let Some(rm) = resolver.methods.get(&mk) else {
                continue;
            };
            let Some(target) = rm.target_class.as_deref() else {
                continue;
            };
            let dst_owner = resolve_target(target);
            if dst_owner == cf.this_class {
                continue;
            }
            report.relocations.push(StaticRelocation {
                is_method: true,
                src_owner: cf.this_class.clone(),
                name: m.name.clone(),
                descriptor: m.descriptor.clone(),
                dst_owner,
                rule: AffinityRule::MappedTarget,
                host_has_zero_uses: false,
            });
            *report
                .counts_by_rule
                .entry(AffinityRule::MappedTarget)
                .or_default() += 1;
        }
    }

    report
}

/// Applies the high-confidence + clustered static relocations in `report` directly to `classes`,
/// `lifted_by_class`, `resolver`, `hierarchy`, `internal_classes`, and all IR/auxiliary maps.
///
/// Returns `(methods_moved, fields_moved, synthetic_classes_created)`.
#[allow(clippy::too_many_arguments)]
pub fn apply_static_relocations(
    report: &StaticAffinityReport,
    classes: &mut Vec<ClassFile>,
    lifted_by_class: &mut Vec<Vec<IrMethod>>,
    resolver: &mut NameResolver,
    hierarchy: &mut ClassHierarchy,
    internal_classes: &mut BTreeSet<String>,
    hoisted_field_inits: &mut HashMap<StaticFieldKey, IrExpr>,
    wasm_kernels: &mut crate::WasmKernels,
    dropped_params: &mut DroppedParamsMap,
    async_methods: &mut BTreeSet<MethodKey>,
    monitor_methods: &mut BTreeSet<MethodKey>,
    sync_methods: &mut BTreeSet<MethodKey>,
    conditional_bodies: &mut BTreeSet<MethodKey>,
    dead_fields: &HashSet<StaticFieldKey>,
    inlined_wrappers: &HashSet<MethodKey>,
) -> (usize, usize, usize) {
    if report.relocations.is_empty() {
        return (0, 0, 0);
    }

    let mut class_idx: HashMap<String, usize> = classes
        .iter()
        .enumerate()
        .map(|(i, c)| (c.this_class.clone(), i))
        .collect();

    // 1. Inspect every class's `<clinit>` to classify which static fields are safe to relocate.
    //    - If `src.<clinit>` doesn't reference `fk`, `fk` is trivially safe to move.
    //    - If `src.<clinit>` is a single straight-line block (`Return(None)`), `fk` is written by
    //      exactly one `PutStatic` whose RHS has no local/temp/stackreg refs and no self-reads of
    //      other fields in `src`, we can cleanly extract that `PutStatic` into `dst.<clinit>`.
    //    - Otherwise (multi-block/looped `<clinit>`, multi-write, or intra-`<clinit>` dependency),
    //      keep `fk` in `src` so `<clinit>` semantics are 100% preserved.
    let mut unsafe_fields: HashSet<StaticFieldKey> = HashSet::new();
    // `clinit_extractable`: `(src_cls, name, desc) -> stmt_index in src.<clinit>.blocks[0].stmts`
    let mut clinit_extractable: HashMap<StaticFieldKey, usize> = HashMap::new();

    // Explicit mapping targets take their initialisers with them, linked ones included. The
    // heuristic pass keeps to the conservative rules below.
    let mapped_only = report
        .relocations
        .iter()
        .all(|r| r.rule == AffinityRule::MappedTarget);
    let first_use = if mapped_only {
        HashSet::new()
    } else {
        crate::initialization::first_use_owners(classes, lifted_by_class, hoisted_field_inits)
    };
    let linked_rewrite = mapped_only.then(|| {
        let lifted: BTreeMap<String, (usize, &[IrMethod])> = classes
            .iter()
            .zip(lifted_by_class.iter())
            .enumerate()
            .map(|(i, (cf, irs))| (cf.this_class.clone(), (i, irs.as_slice())))
            .collect();
        let wanted: BTreeMap<StaticFieldKey, String> = report
            .relocations
            .iter()
            .filter(|r| !r.is_method && r.src_owner != r.dst_owner)
            .map(|r| {
                (
                    (r.src_owner.clone(), r.name.clone(), r.descriptor.clone()),
                    r.dst_owner.clone(),
                )
            })
            .filter(|(fk, _)| {
                !dead_fields.contains(fk)
                    && class_idx.get(&fk.0).is_some_and(|&ci| {
                        classes[ci].fields.iter().any(|f| {
                            f.access_flags.is_static() && f.name == fk.1 && f.descriptor == fk.2
                        })
                    })
            })
            .collect();
        // initialisers the mapping moves as a whole
        let whole: BTreeMap<String, String> = report
            .relocations
            .iter()
            .filter(|r| r.is_method && r.name == "<clinit>" && r.src_owner != r.dst_owner)
            .map(|r| (r.src_owner.clone(), r.dst_owner.clone()))
            .collect();
        let plan = linked_inits::plan(
            &lifted,
            &wanted,
            async_methods,
            internal_classes,
            hierarchy,
            &whole,
        );
        for (fk, reason) in &plan.blocked {
            eprintln!(
                "warning: mapping target for static field {}.{}:{} not applied: {reason}",
                fk.0, fk.1, fk.2
            );
        }
        unsafe_fields.extend(plan.blocked.keys().cloned());
        plan.rewrite(|class| {
            lifted
                .get(class)
                .and_then(|(_, irs)| irs.iter().find(|m| m.method_name == "<clinit>"))
        })
    });

    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        if mapped_only {
            break;
        }
        let Some(clinit) = irs.iter().find(|m| m.method_name == "<clinit>") else {
            continue;
        };
        let is_async_clinit = async_methods.contains(&(
            cf.this_class.clone(),
            "<clinit>".to_string(),
            "()V".to_string(),
        ));
        let straight_line = !is_async_clinit
            && clinit.blocks.len() == 1
            && matches!(clinit.blocks[0].terminator, IrTerminator::Return(None));

        if !straight_line {
            let mut touched: HashSet<StaticFieldKey> = HashSet::new();
            collect_static_field_refs_in_method(clinit, &mut touched);
            for fk in touched {
                if fk.0 == cf.this_class {
                    unsafe_fields.insert(fk);
                }
            }
            continue;
        }

        let stmts = &clinit.blocks[0].stmts;
        let mut write_indices: HashMap<StaticFieldKey, Vec<usize>> = HashMap::new();
        let mut read_fields: HashSet<StaticFieldKey> = HashSet::new();
        for (si, st) in stmts.iter().enumerate() {
            match st {
                IrStmt::PutStatic { field, value } if field.owner == cf.this_class => {
                    let fk = (
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    write_indices.entry(fk).or_default().push(si);
                    collect_static_field_refs_in_expr(value, &mut read_fields);
                }
                _ => {
                    collect_static_field_refs_in_stmt(st, &mut read_fields);
                }
            }
        }
        // Any field read anywhere inside `<clinit>` (aliasing or loop state) stays put.
        for fk in &read_fields {
            if fk.0 == cf.this_class {
                unsafe_fields.insert(fk.clone());
            }
        }
        for (fk, idxs) in write_indices {
            if idxs.len() != 1 || unsafe_fields.contains(&fk) {
                unsafe_fields.insert(fk);
                continue;
            }
            let si = idxs[0];
            if let IrStmt::PutStatic { value, .. } = &stmts[si] {
                if expr_uses_locals_or_self_statics(value, &cf.this_class) {
                    unsafe_fields.insert(fk);
                } else {
                    clinit_extractable.insert(fk, si);
                }
            }
        }
    }

    // 2. Filter relocations to valid, live, safe entries and create needed synthetic classes.
    let mut method_moves: Vec<&StaticRelocation> = Vec::new();
    let mut field_moves: Vec<&StaticRelocation> = Vec::new();
    let mut needed_synthetic: BTreeSet<String> = BTreeSet::new();

    let method_triggers_dst_first = |src_ci: usize, name: &str, desc: &str, dst: &str| -> bool {
        fn expr_triggers_first(e: &IrExpr, dst: &str) -> bool {
            match e {
                IrExpr::GetStatic { field, .. } => field.owner == dst,
                IrExpr::ArrayInit { elements, .. } => elements
                    .first()
                    .is_some_and(|first| expr_triggers_first(first, dst)),
                _ => false,
            }
        }
        let Some(ir) = lifted_by_class[src_ci]
            .iter()
            .find(|m| m.is_static && m.method_name == name && m.descriptor == desc)
        else {
            return false;
        };
        let [block] = ir.blocks.as_slice() else {
            return false;
        };
        if !block.exception_edges.is_empty() || !block.stmts.is_empty() {
            return false;
        }
        matches!(&block.terminator, IrTerminator::Return(Some(e)) if expr_triggers_first(e, dst))
    };

    let mut clinit_moves: Vec<&StaticRelocation> = Vec::new();
    for r in &report.relocations {
        if r.src_owner == r.dst_owner
            || !class_idx.contains_key(&r.src_owner)
            || first_use.contains(&r.src_owner)
        {
            continue;
        }
        if first_use.contains(&r.dst_owner) {
            // A static method on a `<clinit>`-free class whose very first observable action
            // unconditionally reads a static field of `dst_owner` (e.g. a scattered enum `values()`
            // returning `[Dst.A, Dst.B, ...]`) already triggers `dst_owner.<clinit>` on entry, so
            // relocating it onto `dst_owner` preserves JVMS first-use semantics exactly.
            let allow_method = r.is_method
                && r.name != "<clinit>"
                && method_triggers_dst_first(
                    class_idx[&r.src_owner],
                    &r.name,
                    &r.descriptor,
                    &r.dst_owner,
                );
            if !allow_method {
                continue;
            }
        }
        if r.is_method && r.name == "<clinit>" {
            if !class_idx.contains_key(&r.dst_owner) {
                needed_synthetic.insert(r.dst_owner.clone());
            }
            clinit_moves.push(r);
        } else if r.is_method {
            let mk = (r.src_owner.clone(), r.name.clone(), r.descriptor.clone());
            if inlined_wrappers.contains(&mk) {
                continue;
            }
            let src_ci = class_idx[&r.src_owner];
            let exists = classes[src_ci].methods.iter().any(|m| {
                m.access_flags.is_static() && m.name == r.name && m.descriptor == r.descriptor
            });
            if !exists {
                continue;
            }
            if !class_idx.contains_key(&r.dst_owner) {
                needed_synthetic.insert(r.dst_owner.clone());
            }
            method_moves.push(r);
        } else {
            let fk = (r.src_owner.clone(), r.name.clone(), r.descriptor.clone());
            if dead_fields.contains(&fk) || unsafe_fields.contains(&fk) {
                continue;
            }
            let src_ci = class_idx[&r.src_owner];
            let exists = classes[src_ci].fields.iter().any(|f| {
                f.access_flags.is_static() && f.name == r.name && f.descriptor == r.descriptor
            });
            if !exists {
                continue;
            }
            if !class_idx.contains_key(&r.dst_owner) {
                needed_synthetic.insert(r.dst_owner.clone());
            }
            field_moves.push(r);
        }
    }

    if method_moves.is_empty() && field_moves.is_empty() && clinit_moves.is_empty() {
        return (0, 0, 0);
    }

    let mut synthetic_created = 0usize;
    let mapped_targets: HashSet<&str> = report
        .relocations
        .iter()
        .filter(|r| r.rule == AffinityRule::MappedTarget)
        .map(|r| r.dst_owner.as_str())
        .collect();
    for syn_obf in &needed_synthetic {
        if class_idx.contains_key(syn_obf) {
            continue;
        }
        let mapped_path = syn_obf.strip_prefix('$').unwrap_or(syn_obf).to_string();
        let ts_name = mapped_path
            .rsplit('/')
            .next()
            .unwrap_or(&mapped_path)
            .to_string();
        let provenance = if mapped_targets.contains(syn_obf.as_str()) {
            "mapped synthetic class".to_string()
        } else {
            "clustered scattered statics".to_string()
        };
        let new_ci = classes.len();
        classes.push(ClassFile {
            minor_version: 0,
            major_version: 49,
            constant_pool: ConstantPool {
                entries: Vec::new(),
            },
            access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::SUPER_OR_SYNCHRONIZED),
            this_class: syn_obf.clone(),
            super_class: Some("java/lang/Object".to_string()),
            interfaces: Vec::new(),
            fields: Vec::new(),
            methods: Vec::new(),
            source_file: None,
            signature: None,
            inner_classes: Vec::new(),
        });
        lifted_by_class.push(Vec::new());
        internal_classes.insert(syn_obf.clone());
        resolver.classes.insert(
            syn_obf.clone(),
            ResolvedClass {
                obf_name: syn_obf.clone(),
                mapped_path,
                ts_name,
                provenance,
            },
        );
        class_idx.insert(syn_obf.clone(), new_ci);
        synthetic_created += 1;
    }

    // Track all used TS member names on each class (including superclasses AND subclasses)
    // so relocated static fields/methods never collide on the TypeScript static side (TS2417).
    let mut subclasses_by_cls: HashMap<String, Vec<String>> = HashMap::new();
    for cf in classes.iter() {
        let mut cur = hierarchy.superclass(&cf.this_class);
        while let Some(sup) = cur {
            subclasses_by_cls
                .entry(sup.to_string())
                .or_default()
                .push(cf.this_class.clone());
            cur = hierarchy.superclass(sup);
        }
    }
    let mut used_ts_names: HashMap<String, HashSet<String>> = HashMap::new();
    for cf in classes.iter() {
        let mut names: HashSet<String> = HashSet::new();
        let mut cur: Option<&str> = Some(cf.this_class.as_str());
        while let Some(c) = cur {
            if let Some(&ci) = class_idx.get(c) {
                for f in &classes[ci].fields {
                    if let Some(rf) =
                        resolver
                            .fields
                            .get(&(c.to_string(), f.name.clone(), f.descriptor.clone()))
                    {
                        names.insert(rf.ts_name.clone());
                    }
                }
                for m in &classes[ci].methods {
                    if let Some(rm) =
                        resolver
                            .methods
                            .get(&(c.to_string(), m.name.clone(), m.descriptor.clone()))
                    {
                        names.insert(rm.ts_name.clone());
                    }
                }
            }
            cur = hierarchy.superclass(c);
        }
        if let Some(subs) = subclasses_by_cls.get(&cf.this_class) {
            for sub in subs {
                if let Some(&sci) = class_idx.get(sub) {
                    for f in &classes[sci].fields {
                        if let Some(rf) = resolver.fields.get(&(
                            sub.clone(),
                            f.name.clone(),
                            f.descriptor.clone(),
                        )) {
                            names.insert(rf.ts_name.clone());
                        }
                    }
                    for m in &classes[sci].methods {
                        if let Some(rm) = resolver.methods.get(&(
                            sub.clone(),
                            m.name.clone(),
                            m.descriptor.clone(),
                        )) {
                            names.insert(rm.ts_name.clone());
                        }
                    }
                }
            }
        }
        used_ts_names.insert(cf.this_class.clone(), names);
    }

    let allocate_unique_ts_name =
        |used: &mut HashMap<String, HashSet<String>>, dst: &str, base: &str| -> String {
            let mut chosen = base.to_string();
            let mut n = 2usize;
            while used.get(dst).is_some_and(|s| s.contains(&chosen)) {
                chosen = format!("{base}_{n}");
                n += 1;
            }
            used.entry(dst.to_string())
                .or_default()
                .insert(chosen.clone());
            // Propagate to superclasses & subclasses so later moves in the same hierarchy don't collide.
            let mut sup = hierarchy.superclass(dst);
            while let Some(s) = sup {
                used.entry(s.to_string())
                    .or_default()
                    .insert(chosen.clone());
                sup = hierarchy.superclass(s);
            }
            if let Some(subs) = subclasses_by_cls.get(dst) {
                for sub in subs {
                    used.entry(sub.clone()).or_default().insert(chosen.clone());
                }
            }
            chosen
        };

    // 3. Move static fields & queue their extracted `<clinit>` PutStatic statements.
    let mut field_remap: HashMap<StaticFieldKey, (String, String)> = HashMap::new();
    let mut removed_clinit_stmts: HashMap<String, HashSet<usize>> = HashMap::new();
    let mut appended_clinit_stmts: BTreeMap<String, Vec<IrStmt>> = BTreeMap::new();
    let mut fields_moved = 0usize;

    for (seq, r) in field_moves.iter().enumerate() {
        let fk = (r.src_owner.clone(), r.name.clone(), r.descriptor.clone());
        let src_ci = class_idx[&r.src_owner];
        let dst_ci = class_idx[&r.dst_owner];
        let Some(pos) = classes[src_ci].fields.iter().position(|f| {
            f.access_flags.is_static() && f.name == r.name && f.descriptor == r.descriptor
        }) else {
            continue;
        };
        let mut finfo = classes[src_ci].fields.remove(pos);
        let new_obf_name = format!("$rf_{}_{}_{}", r.src_owner.replace('/', "_"), r.name, seq);
        finfo.name = new_obf_name.clone();
        classes[dst_ci].fields.push(finfo);

        if let Some(orig_rf) = resolver.fields.get(&fk).cloned() {
            let mut new_rf = orig_rf;
            new_rf.ts_name =
                allocate_unique_ts_name(&mut used_ts_names, &r.dst_owner, &new_rf.ts_name);
            new_rf.obf_owner = r.dst_owner.clone();
            new_rf.obf_name = new_obf_name.clone();
            resolver.fields.insert(
                (
                    r.dst_owner.clone(),
                    new_obf_name.clone(),
                    r.descriptor.clone(),
                ),
                new_rf,
            );
        }
        if let Some(init_expr) = hoisted_field_inits.remove(&fk) {
            hoisted_field_inits.insert(
                (
                    r.dst_owner.clone(),
                    new_obf_name.clone(),
                    r.descriptor.clone(),
                ),
                init_expr,
            );
        }
        if let Some(&si) = clinit_extractable.get(&fk)
            && let Some(clinit) = lifted_by_class[src_ci]
                .iter()
                .find(|m| m.method_name == "<clinit>")
            && let Some(st) = clinit.blocks[0].stmts.get(si)
        {
            removed_clinit_stmts
                .entry(r.src_owner.clone())
                .or_default()
                .insert(si);
            appended_clinit_stmts
                .entry(r.dst_owner.clone())
                .or_default()
                .push(st.clone());
        }

        field_remap.insert(fk, (r.dst_owner.clone(), new_obf_name));
        fields_moved += 1;
    }

    // Apply `<clinit>` removals & appends.
    for (src_cls, removed) in removed_clinit_stmts {
        let src_ci = class_idx[&src_cls];
        if let Some(clinit) = lifted_by_class[src_ci]
            .iter_mut()
            .find(|m| m.method_name == "<clinit>")
            && let Some(b0) = clinit.blocks.first_mut()
        {
            let mut keep = Vec::with_capacity(b0.stmts.len().saturating_sub(removed.len()));
            for (si, st) in b0.stmts.drain(..).enumerate() {
                if !removed.contains(&si) {
                    keep.push(st);
                }
            }
            b0.stmts = keep;
        }
    }
    for (dst_cls, stmts) in appended_clinit_stmts {
        let dst_ci = class_idx[&dst_cls];
        ensure_clinit(classes, lifted_by_class, resolver, dst_ci, &dst_cls);
        if let Some(clinit) = lifted_by_class[dst_ci]
            .iter_mut()
            .find(|m| m.method_name == "<clinit>")
            && let Some(b0) = clinit.blocks.first_mut()
        {
            b0.stmts.extend(stmts);
        }
    }

    let mut methods_moved_clinit = 0usize;

    // Initialisers that move with explicitly mapped fields, ordered inside each destination.
    if let Some(rewrite) = &linked_rewrite {
        let destinations: Vec<String> = rewrite.destinations().cloned().collect();
        for dst in destinations {
            if let Some(&dst_ci) = class_idx.get(&dst) {
                ensure_clinit(classes, lifted_by_class, resolver, dst_ci, &dst);
            }
        }
        for (cf, irs) in classes.iter().zip(lifted_by_class.iter_mut()) {
            if let Some(clinit) = irs.iter_mut().find(|m| m.method_name == "<clinit>") {
                rewrite.apply(&cf.this_class, clinit);
            }
        }
    }

    // What is left of a mapped `<clinit>` follows once its fields' initialisers have gone.
    for r in &clinit_moves {
        let (src_ci, dst_ci) = (class_idx[&r.src_owner], class_idx[&r.dst_owner]);
        let Some(src_pos) = lifted_by_class[src_ci]
            .iter()
            .position(|m| m.method_name == "<clinit>")
        else {
            continue;
        };
        ensure_clinit(classes, lifted_by_class, resolver, dst_ci, &r.dst_owner);
        let dst_pos = lifted_by_class[dst_ci]
            .iter()
            .position(|m| m.method_name == "<clinit>")
            .expect("ensure_clinit adds one");
        let is_async = |class: &str| {
            async_methods.contains(&(class.to_string(), "<clinit>".to_string(), "()V".to_string()))
        };
        let merged = if is_async(&r.src_owner) || is_async(&r.dst_owner) {
            Err("an initialiser is asynchronous")
        } else {
            linked_inits::merge_clinit(
                &lifted_by_class[src_ci][src_pos],
                &lifted_by_class[dst_ci][dst_pos],
            )
        };
        match merged {
            Ok(merged) => {
                lifted_by_class[dst_ci][dst_pos] = merged;
                lifted_by_class[src_ci].remove(src_pos);
                classes[src_ci].methods.retain(|m| m.name != "<clinit>");
                methods_moved_clinit += 1;
            }
            Err(reason) => eprintln!(
                "warning: mapping target for {}.<clinit> not applied: {reason}",
                r.src_owner
            ),
        }
    }

    // 4. Move static methods (`MethodInfo` + `IrMethod` + resolver + auxiliary maps).
    let mut method_remap: HashMap<MethodKey, (String, String)> = HashMap::new();
    let mut methods_moved = methods_moved_clinit;

    for (seq, r) in method_moves.iter().enumerate() {
        let mk = (r.src_owner.clone(), r.name.clone(), r.descriptor.clone());
        let src_ci = class_idx[&r.src_owner];
        let dst_ci = class_idx[&r.dst_owner];
        let Some(mpos) = classes[src_ci].methods.iter().position(|m| {
            m.access_flags.is_static() && m.name == r.name && m.descriptor == r.descriptor
        }) else {
            continue;
        };
        let Some(ipos) = lifted_by_class[src_ci].iter().position(|ir| {
            ir.is_static && ir.method_name == r.name && ir.descriptor == r.descriptor
        }) else {
            continue;
        };
        let mut minfo = classes[src_ci].methods.remove(mpos);
        let mut ir = lifted_by_class[src_ci].remove(ipos);
        let new_obf_name = format!("$rm_{}_{}_{}", r.src_owner.replace('/', "_"), r.name, seq);
        minfo.name = new_obf_name.clone();
        ir.class_name = r.dst_owner.clone();
        ir.method_name = new_obf_name.clone();
        classes[dst_ci].methods.push(minfo);
        lifted_by_class[dst_ci].push(ir);

        let new_mk = (
            r.dst_owner.clone(),
            new_obf_name.clone(),
            r.descriptor.clone(),
        );
        if let Some(orig_rm) = resolver.methods.get(&mk).cloned() {
            let mut new_rm = orig_rm;
            new_rm.ts_name =
                allocate_unique_ts_name(&mut used_ts_names, &r.dst_owner, &new_rm.ts_name);
            new_rm.obf_owner = r.dst_owner.clone();
            new_rm.obf_name = new_obf_name.clone();
            resolver.methods.insert(new_mk.clone(), new_rm);
        }
        if let Some(kernel) = wasm_kernels.remove(&mk) {
            wasm_kernels.insert(new_mk.clone(), kernel);
        }
        if let Some(dp) = dropped_params.remove(&mk) {
            dropped_params.insert(new_mk.clone(), dp);
        }
        if async_methods.remove(&mk) {
            async_methods.insert(new_mk.clone());
        }
        if monitor_methods.remove(&mk) {
            monitor_methods.insert(new_mk.clone());
        }
        if sync_methods.remove(&mk) {
            sync_methods.insert(new_mk.clone());
        }
        if conditional_bodies.remove(&mk) {
            conditional_bodies.insert(new_mk.clone());
        }

        method_remap.insert(mk, (r.dst_owner.clone(), new_obf_name));
        methods_moved += 1;
    }

    // 5. Rewrite EVERY static field & static method reference across all IR methods and hoisted inits.
    //    Walk `hierarchy.superclass(...)` so static accesses through a subclass resolve cleanly.
    for class_irs in lifted_by_class.iter_mut() {
        for ir in class_irs.iter_mut() {
            for b in &mut ir.blocks {
                for s in &mut b.stmts {
                    remap_all_statics_stmt(s, &field_remap, &method_remap, hierarchy);
                }
                remap_all_statics_term(&mut b.terminator, &field_remap, &method_remap, hierarchy);
            }
        }
    }
    for expr in hoisted_field_inits.values_mut() {
        remap_all_statics_expr(expr, &field_remap, &method_remap, hierarchy);
    }

    *hierarchy = ClassHierarchy::from_classes(classes);
    (methods_moved, fields_moved, synthetic_created)
}

/// Gives `classes[ci]` an empty `<clinit>` if it has none.
fn ensure_clinit(
    classes: &mut [ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    resolver: &mut NameResolver,
    ci: usize,
    class: &str,
) {
    if lifted_by_class[ci]
        .iter()
        .any(|m| m.method_name == "<clinit>")
    {
        return;
    }
    classes[ci].methods.push(MethodInfo {
        access_flags: AccessFlags(AccessFlags::STATIC),
        name: "<clinit>".to_string(),
        descriptor: "()V".to_string(),
        code: Some(CodeAttribute {
            max_stack: 0,
            max_locals: 0,
            raw_code: Vec::new(),
            instructions: Vec::new(),
            exception_table: Vec::new(),
            line_numbers: Vec::new(),
            local_variables: Vec::new(),
        }),
        exceptions: Vec::new(),
        signature: None,
    });
    lifted_by_class[ci].push(IrMethod {
        class_name: class.to_string(),
        method_name: "<clinit>".to_string(),
        descriptor: "()V".to_string(),
        is_static: true,
        params: Vec::new(),
        return_type: ReturnType::Void,
        blocks: vec![IrBlock {
            id: 0,
            start_pc: 0,
            stmts: Vec::new(),
            terminator: IrTerminator::Return(None),
            exception_edges: Vec::new(),
            is_handler_entry: false,
            handler_catch_type: None,
        }],
        locals: BTreeMap::new(),
        slot_names: BTreeMap::new(),
        slot_origins: BTreeMap::new(),
        stack_regs: BTreeMap::new(),
    });
    resolver.methods.insert(
        (class.to_string(), "<clinit>".to_string(), "()V".to_string()),
        ResolvedMethod {
            obf_owner: class.to_string(),
            obf_name: "<clinit>".to_string(),
            obf_descriptor: "()V".to_string(),
            ts_name: "$clinit".to_string(),
            target_class: None,
            is_override: false,
            is_jdk_override: false,
            is_static: true,
            fire_and_forget: false,
            param_names: BTreeMap::new(),
            local_names: BTreeMap::new(),
            local_webs: Vec::new(),
            provenance: format!("obf: {class}.<clinit>()V"),
        },
    );
}

fn lookup_field_remap<'a>(
    owner: &str,
    name: &str,
    desc: &str,
    field_remap: &'a HashMap<StaticFieldKey, (String, String)>,
    hierarchy: &ClassHierarchy,
) -> Option<&'a (String, String)> {
    let mut cur = Some(owner);
    while let Some(c) = cur {
        let key = (c.to_string(), name.to_string(), desc.to_string());
        if let Some(hit) = field_remap.get(&key) {
            return Some(hit);
        }
        cur = hierarchy.superclass(c);
    }
    None
}

fn lookup_method_remap<'a>(
    owner: &str,
    name: &str,
    desc: &str,
    method_remap: &'a HashMap<MethodKey, (String, String)>,
    hierarchy: &ClassHierarchy,
) -> Option<&'a (String, String)> {
    let mut cur = Some(owner);
    while let Some(c) = cur {
        let key = (c.to_string(), name.to_string(), desc.to_string());
        if let Some(hit) = method_remap.get(&key) {
            return Some(hit);
        }
        cur = hierarchy.superclass(c);
    }
    None
}

fn remap_all_statics_expr(
    expr: &mut IrExpr,
    field_remap: &HashMap<StaticFieldKey, (String, String)>,
    method_remap: &HashMap<MethodKey, (String, String)>,
    hierarchy: &ClassHierarchy,
) {
    match expr {
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            if let Some((new_owner, new_name)) = lookup_field_remap(
                &field.owner,
                &field.name,
                &field.descriptor,
                field_remap,
                hierarchy,
            ) {
                field.owner = new_owner.clone();
                field.name = new_name.clone();
            }
        }
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if matches!(kind, InvokeKind::Static)
                && let Some((new_owner, new_name)) = lookup_method_remap(
                    &method.owner,
                    &method.name,
                    &method.descriptor,
                    method_remap,
                    hierarchy,
                )
            {
                method.owner = new_owner.clone();
                method.name = new_name.clone();
            }
            if let Some(r) = receiver {
                remap_all_statics_expr(r, field_remap, method_remap, hierarchy);
            }
            for a in args {
                remap_all_statics_expr(a, field_remap, method_remap, hierarchy);
            }
        }
        IrExpr::GetField { receiver, .. } | IrExpr::PostIncField { receiver, .. } => {
            remap_all_statics_expr(receiver, field_remap, method_remap, hierarchy);
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            remap_all_statics_expr(lhs, field_remap, method_remap, hierarchy);
            remap_all_statics_expr(rhs, field_remap, method_remap, hierarchy);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            remap_all_statics_expr(operand, field_remap, method_remap, hierarchy);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            remap_all_statics_expr(array, field_remap, method_remap, hierarchy);
            remap_all_statics_expr(index, field_remap, method_remap, hierarchy);
        }
        IrExpr::NewObject { args, .. } | IrExpr::NewExternal { args, .. } => {
            for a in args {
                remap_all_statics_expr(a, field_remap, method_remap, hierarchy);
            }
        }
        IrExpr::ArrayInit { elements, .. } => {
            for e in elements {
                remap_all_statics_expr(e, field_remap, method_remap, hierarchy);
            }
        }
        IrExpr::MultiANewArray { dims, .. } => {
            for d in dims {
                remap_all_statics_expr(d, field_remap, method_remap, hierarchy);
            }
        }
        IrExpr::StringConcat(parts) => {
            for p in parts {
                remap_all_statics_expr(p, field_remap, method_remap, hierarchy);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            remap_all_statics_cond(cond, field_remap, method_remap, hierarchy);
            remap_all_statics_expr(then_expr, field_remap, method_remap, hierarchy);
            remap_all_statics_expr(else_expr, field_remap, method_remap, hierarchy);
        }
        IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::Null
        | IrExpr::This(_)
        | IrExpr::Local(..)
        | IrExpr::Temp(..)
        | IrExpr::StackReg(..)
        | IrExpr::Alloc(_)
        | IrExpr::PostIncLocal { .. } => {}
    }
}

fn remap_all_statics_cond(
    cond: &mut IrCondition,
    field_remap: &HashMap<StaticFieldKey, (String, String)>,
    method_remap: &HashMap<MethodKey, (String, String)>,
    hierarchy: &ClassHierarchy,
) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            remap_all_statics_expr(lhs, field_remap, method_remap, hierarchy);
            remap_all_statics_expr(rhs, field_remap, method_remap, hierarchy);
        }
        IrCondition::IsNull { expr, .. } => {
            remap_all_statics_expr(expr, field_remap, method_remap, hierarchy);
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            remap_all_statics_cond(a, field_remap, method_remap, hierarchy);
            remap_all_statics_cond(b, field_remap, method_remap, hierarchy);
        }
    }
}

fn remap_all_statics_stmt(
    stmt: &mut IrStmt,
    field_remap: &HashMap<StaticFieldKey, (String, String)>,
    method_remap: &HashMap<MethodKey, (String, String)>,
    hierarchy: &ClassHierarchy,
) {
    match stmt {
        IrStmt::PutStatic { field, value } => {
            if let Some((new_owner, new_name)) = lookup_field_remap(
                &field.owner,
                &field.name,
                &field.descriptor,
                field_remap,
                hierarchy,
            ) {
                field.owner = new_owner.clone();
                field.name = new_name.clone();
            }
            remap_all_statics_expr(value, field_remap, method_remap, hierarchy);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            remap_all_statics_expr(receiver, field_remap, method_remap, hierarchy);
            remap_all_statics_expr(value, field_remap, method_remap, hierarchy);
        }
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => {
            remap_all_statics_expr(value, field_remap, method_remap, hierarchy);
        }
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            remap_all_statics_expr(array, field_remap, method_remap, hierarchy);
            remap_all_statics_expr(index, field_remap, method_remap, hierarchy);
            remap_all_statics_expr(value, field_remap, method_remap, hierarchy);
        }
    }
}

fn remap_all_statics_term(
    term: &mut IrTerminator,
    field_remap: &HashMap<StaticFieldKey, (String, String)>,
    method_remap: &HashMap<MethodKey, (String, String)>,
    hierarchy: &ClassHierarchy,
) {
    match term {
        IrTerminator::CondBranch { cond, .. } => {
            remap_all_statics_cond(cond, field_remap, method_remap, hierarchy);
        }
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => {
            remap_all_statics_expr(expr, field_remap, method_remap, hierarchy);
        }
        _ => {}
    }
}

fn collect_static_field_refs_in_expr(expr: &IrExpr, out: &mut HashSet<StaticFieldKey>) {
    match expr {
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            out.insert((
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ));
        }
        IrExpr::GetField { receiver, .. } | IrExpr::PostIncField { receiver, .. } => {
            collect_static_field_refs_in_expr(receiver, out);
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_static_field_refs_in_expr(lhs, out);
            collect_static_field_refs_in_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            collect_static_field_refs_in_expr(operand, out);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_static_field_refs_in_expr(array, out);
            collect_static_field_refs_in_expr(index, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_static_field_refs_in_expr(r, out);
            }
            for a in args {
                collect_static_field_refs_in_expr(a, out);
            }
        }
        IrExpr::NewObject { args, .. } | IrExpr::NewExternal { args, .. } => {
            for a in args {
                collect_static_field_refs_in_expr(a, out);
            }
        }
        IrExpr::ArrayInit { elements, .. } => {
            for e in elements {
                collect_static_field_refs_in_expr(e, out);
            }
        }
        IrExpr::MultiANewArray { dims, .. } => {
            for d in dims {
                collect_static_field_refs_in_expr(d, out);
            }
        }
        IrExpr::StringConcat(parts) => {
            for p in parts {
                collect_static_field_refs_in_expr(p, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_static_field_refs_in_cond(cond, out);
            collect_static_field_refs_in_expr(then_expr, out);
            collect_static_field_refs_in_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_static_field_refs_in_cond(cond: &IrCondition, out: &mut HashSet<StaticFieldKey>) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_static_field_refs_in_expr(lhs, out);
            collect_static_field_refs_in_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_static_field_refs_in_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_static_field_refs_in_cond(a, out);
            collect_static_field_refs_in_cond(b, out);
        }
    }
}

fn collect_static_field_refs_in_stmt(stmt: &IrStmt, out: &mut HashSet<StaticFieldKey>) {
    match stmt {
        IrStmt::PutStatic { field, value } => {
            out.insert((
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ));
            collect_static_field_refs_in_expr(value, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_static_field_refs_in_expr(receiver, out);
            collect_static_field_refs_in_expr(value, out);
        }
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_static_field_refs_in_expr(value, out),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_static_field_refs_in_expr(array, out);
            collect_static_field_refs_in_expr(index, out);
            collect_static_field_refs_in_expr(value, out);
        }
    }
}

fn collect_static_field_refs_in_method(m: &IrMethod, out: &mut HashSet<StaticFieldKey>) {
    for b in &m.blocks {
        for s in &b.stmts {
            collect_static_field_refs_in_stmt(s, out);
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => collect_static_field_refs_in_cond(cond, out),
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => collect_static_field_refs_in_expr(expr, out),
            _ => {}
        }
    }
}

fn expr_uses_locals_or_self_statics(expr: &IrExpr, self_cls: &str) -> bool {
    match expr {
        IrExpr::Local(..)
        | IrExpr::Temp(..)
        | IrExpr::StackReg(..)
        | IrExpr::PostIncLocal { .. } => true,
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            field.owner == self_cls
        }
        IrExpr::GetField { receiver, .. } | IrExpr::PostIncField { receiver, .. } => {
            expr_uses_locals_or_self_statics(receiver, self_cls)
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            expr_uses_locals_or_self_statics(lhs, self_cls)
                || expr_uses_locals_or_self_statics(rhs, self_cls)
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            expr_uses_locals_or_self_statics(operand, self_cls)
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            expr_uses_locals_or_self_statics(array, self_cls)
                || expr_uses_locals_or_self_statics(index, self_cls)
        }
        IrExpr::Invoke { receiver, args, .. } => {
            receiver
                .as_deref()
                .is_some_and(|r| expr_uses_locals_or_self_statics(r, self_cls))
                || args
                    .iter()
                    .any(|a| expr_uses_locals_or_self_statics(a, self_cls))
        }
        IrExpr::NewObject { args, .. } | IrExpr::NewExternal { args, .. } => args
            .iter()
            .any(|a| expr_uses_locals_or_self_statics(a, self_cls)),
        IrExpr::ArrayInit { elements, .. } => elements
            .iter()
            .any(|e| expr_uses_locals_or_self_statics(e, self_cls)),
        IrExpr::MultiANewArray { dims, .. } => dims
            .iter()
            .any(|d| expr_uses_locals_or_self_statics(d, self_cls)),
        IrExpr::StringConcat(parts) => parts
            .iter()
            .any(|p| expr_uses_locals_or_self_statics(p, self_cls)),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_uses_locals_or_self_statics(cond, self_cls)
                || expr_uses_locals_or_self_statics(then_expr, self_cls)
                || expr_uses_locals_or_self_statics(else_expr, self_cls)
        }
        _ => false,
    }
}

fn cond_uses_locals_or_self_statics(cond: &IrCondition, self_cls: &str) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_uses_locals_or_self_statics(lhs, self_cls)
                || expr_uses_locals_or_self_statics(rhs, self_cls)
        }
        IrCondition::IsNull { expr, .. } => expr_uses_locals_or_self_statics(expr, self_cls),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_uses_locals_or_self_statics(a, self_cls)
                || cond_uses_locals_or_self_statics(b, self_cls)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn static_method(name: &str, descriptor: &str) -> MethodInfo {
        MethodInfo {
            access_flags: AccessFlags(AccessFlags::PUBLIC | AccessFlags::STATIC),
            name: name.into(),
            descriptor: descriptor.into(),
            code: None,
            exceptions: vec![],
            signature: None,
        }
    }

    #[test]
    fn methods_the_loader_calls_by_name_stay_put() {
        assert!(called_by_name(&static_method(
            "main",
            "([Ljava/lang/String;)V"
        )));
        assert!(called_by_name(&static_method(
            "providesignlink",
            "(Lsign/signlink;)V"
        )));
        assert!(called_by_name(&static_method(
            "provideLoaderApplet",
            "(Ljava/applet/Applet;)V"
        )));
        assert!(!called_by_name(&static_method(
            "provideLoaderApplet",
            "(I)V"
        )));
        assert!(!called_by_name(&static_method(
            "a",
            "(Ljava/applet/Applet;)V"
        )));
    }
}
