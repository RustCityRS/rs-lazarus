use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use lazarus_classfile::{ClassFile, FieldType, MemberRef, ReturnType, parse_method_descriptor};
use lazarus_ir::{
    ClassHierarchy, InvokeKind, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, MethodKey,
    StaticFieldKey,
};

use crate::fields::{stmt_exprs, term_exprs};

/// JVMS 5.5 initializes a class's superclass, then the superinterfaces declaring default
/// methods in recursive declaration order. A class with no initializer of its own can
/// therefore still require first-use initialization. Using an interface itself does not
/// initialize its parents.
pub(crate) fn inherit_first_use(
    classes: &[ClassFile],
    original: &[ClassFile],
    lazy: &mut BTreeSet<String>,
) -> HashMap<String, Vec<String>> {
    let interfaces: HashMap<_, _> = original
        .iter()
        .filter(|cf| cf.access_flags.is_interface())
        .map(|cf| (cf.this_class.as_str(), cf))
        .collect();
    let defaults: HashSet<_> = interfaces
        .values()
        .filter(|cf| {
            lazy.contains(&cf.this_class)
                && cf.methods.iter().any(|m| {
                    !m.access_flags.is_static()
                        && !m.access_flags.is_abstract()
                        && !m.access_flags.is_private()
                })
        })
        .map(|cf| cf.this_class.as_str())
        .collect();

    fn visit<'a>(
        name: &'a str,
        interfaces: &HashMap<&str, &'a ClassFile>,
        defaults: &HashSet<&str>,
        seen: &mut HashSet<&'a str>,
        order: &mut Vec<String>,
    ) {
        if !seen.insert(name) {
            return;
        }
        if let Some(iface) = interfaces.get(name) {
            for parent in &iface.interfaces {
                visit(parent, interfaces, defaults, seen, order);
            }
            if defaults.contains(name) {
                order.push(name.to_string());
            }
        }
    }

    let mut prerequisites = HashMap::new();
    if !defaults.is_empty() {
        for cf in classes.iter().filter(|cf| !cf.access_flags.is_interface()) {
            let mut order = Vec::new();
            let mut seen = HashSet::new();
            for name in &cf.interfaces {
                visit(name, &interfaces, &defaults, &mut seen, &mut order);
            }
            if !order.is_empty() {
                lazy.insert(cf.this_class.clone());
                prerequisites.insert(cf.this_class.clone(), order);
            }
        }
    }
    loop {
        let before = lazy.len();
        for cf in classes {
            if cf
                .super_class
                .as_ref()
                .is_some_and(|sup| lazy.contains(sup))
            {
                lazy.insert(cf.this_class.clone());
            }
        }
        if before == lazy.len() {
            return prerequisites;
        }
    }
}

/// Moving a static member changes which class a getstatic, putstatic or invokestatic
/// initializes. Only move between owners whose initialization is independent of first use.
pub(crate) fn first_use_owners(
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    hoisted: &HashMap<StaticFieldKey, IrExpr>,
) -> HashSet<String> {
    first_use_owners_with_intern(classes, methods, hoisted, &HashSet::new(), &HashSet::new())
}

/// Like [`first_use_owners`], additionally allowing order-independent intern factory calls
/// (e.g. `JagString.fromLiteral('...')`), self-aliases of earlier static fields, and static-free
/// object constructors whose target class is itself independent of first-use order.
pub(crate) fn first_use_owners_with_intern(
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    hoisted: &HashMap<StaticFieldKey, IrExpr>,
    intern_factories: &HashSet<MethodKey>,
    static_free_ctors: &HashSet<(String, String)>,
) -> HashSet<String> {
    let allow_extended = !intern_factories.is_empty();
    let mut owners = HashSet::new();
    let mut new_deps: HashMap<String, HashSet<String>> = HashMap::new();
    for (class, methods) in classes.iter().zip(methods) {
        let owner = &class.this_class;
        let mut class_new_deps = HashSet::new();
        let mut seen_self: HashSet<(String, String)> = HashSet::new();
        let mut ordered_declaration = false;
        for f in class.fields.iter().filter(|f| f.access_flags.is_static()) {
            let key = (owner.clone(), f.name.clone(), f.descriptor.clone());
            if let Some(v) = hoisted.get(&key) {
                let ok = if allow_extended {
                    independent_value_extended(
                        v,
                        owner,
                        &seen_self,
                        intern_factories,
                        static_free_ctors,
                        &mut class_new_deps,
                    )
                } else {
                    independent_value(v)
                };
                if !ok {
                    ordered_declaration = true;
                    break;
                }
                seen_self.insert((f.name.clone(), f.descriptor.clone()));
            }
        }
        let ordered_body = methods
            .iter()
            .find(|m| m.method_name == "<clinit>")
            .is_some_and(|m| {
                if allow_extended {
                    !independent_initializer_extended(
                        m,
                        &mut seen_self,
                        intern_factories,
                        static_free_ctors,
                        &mut class_new_deps,
                    )
                } else {
                    !independent_initializer(m)
                }
            });
        if ordered_body || ordered_declaration {
            owners.insert(owner.clone());
        } else if !class_new_deps.is_empty() {
            new_deps.insert(owner.clone(), class_new_deps);
        }
    }
    // Initializing a subclass also initializes its superclass and can initialize
    // superinterfaces that declare default methods. Preserve those triggers as well.
    loop {
        let before = owners.len();
        for class in classes {
            if class
                .super_class
                .as_ref()
                .is_some_and(|s| owners.contains(s))
                || class.interfaces.iter().any(|i| owners.contains(i))
                || new_deps
                    .get(&class.this_class)
                    .is_some_and(|deps| deps.iter().any(|d| owners.contains(d)))
            {
                owners.insert(class.this_class.clone());
            }
        }
        if before == owners.len() {
            return owners;
        }
    }
}

fn independent_initializer(method: &IrMethod) -> bool {
    let [block] = method.blocks.as_slice() else {
        return false;
    };
    block.exception_edges.is_empty()
        && matches!(block.terminator, IrTerminator::Return(None))
        && block.stmts.iter().all(|stmt| match stmt {
            IrStmt::PutStatic { field, value } => {
                field.owner == method.class_name && independent_value(value)
            }
            _ => false,
        })
}

fn independent_initializer_extended(
    method: &IrMethod,
    seen_self: &mut HashSet<(String, String)>,
    intern_factories: &HashSet<MethodKey>,
    static_free_ctors: &HashSet<(String, String)>,
    new_deps: &mut HashSet<String>,
) -> bool {
    let [block] = method.blocks.as_slice() else {
        return false;
    };
    if !block.exception_edges.is_empty() || !matches!(block.terminator, IrTerminator::Return(None))
    {
        return false;
    }
    for stmt in &block.stmts {
        let IrStmt::PutStatic { field, value } = stmt else {
            return false;
        };
        if field.owner != method.class_name {
            return false;
        }
        if !independent_value_extended(
            value,
            &method.class_name,
            seen_self,
            intern_factories,
            static_free_ctors,
            new_deps,
        ) {
            return false;
        }
        seen_self.insert((field.name.clone(), field.descriptor.clone()));
    }
    true
}

fn independent_value_extended(
    value: &IrExpr,
    owner: &str,
    seen_self: &HashSet<(String, String)>,
    intern_factories: &HashSet<MethodKey>,
    static_free_ctors: &HashSet<(String, String)>,
    new_deps: &mut HashSet<String>,
) -> bool {
    if independent_value(value) {
        return true;
    }
    match value {
        IrExpr::GetStatic { field, .. } => {
            field.owner == owner
                && seen_self.contains(&(field.name.clone(), field.descriptor.clone()))
        }
        IrExpr::Invoke {
            kind: InvokeKind::Static,
            method,
            receiver: None,
            args,
            ..
        } => {
            intern_factories.contains(&(
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            )) && args.iter().all(independent_value)
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            if static_free_ctors.contains(&(class.clone(), ctor_desc.clone()))
                && args.iter().all(independent_value)
            {
                if class != owner {
                    new_deps.insert(class.clone());
                }
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Values that can be constructed independently of other classes' partially written fields.
fn independent_value(value: &IrExpr) -> bool {
    match value {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_) => true,
        IrExpr::NewArray { length, .. } => {
            matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
        }
        IrExpr::MultiANewArray { dims, .. } => dims
            .iter()
            .all(|d| matches!(d, IrExpr::IntConst(n) if *n >= 0)),
        IrExpr::ArrayInit { elements, .. } => elements.iter().all(independent_value),
        _ => false,
    }
}

/// Encapsulated intern/memoization state (e.g. `JagString.internTable` + `JagString.fromLiteral`)
/// whose lazy initialization and lookups are observationally order-independent across `<clinit>`s.
#[derive(Default)]
pub(crate) struct InternCaches {
    /// Static cache fields accessed solely by an encapsulated intern method (and shutdown clears).
    pub cache_fields: HashSet<StaticFieldKey>,
    /// Static literal factories whose only callers of the intern method pass freshly built objects.
    pub factories: HashSet<MethodKey>,
}

fn is_null_expr(e: &IrExpr) -> bool {
    matches!(e, IrExpr::Null)
        || matches!(e, IrExpr::CheckCast { expr, .. } if matches!(expr.as_ref(), IrExpr::Null))
}

fn is_pure_const(e: &IrExpr) -> bool {
    matches!(
        e,
        IrExpr::Null
            | IrExpr::IntConst(_)
            | IrExpr::LongConst(_)
            | IrExpr::FloatConst(_)
            | IrExpr::DoubleConst(_)
            | IrExpr::StringConst(_)
    )
}

fn is_nullout_helper(m: &IrMethod) -> bool {
    m.is_static
        && m.method_name != "<clinit>"
        && m.blocks.len() == 1
        && m.blocks[0].exception_edges.is_empty()
        && matches!(m.blocks[0].terminator, IrTerminator::Return(None))
        && !m.blocks[0].stmts.is_empty()
        && m.blocks[0]
            .stmts
            .iter()
            .all(|s| matches!(s, IrStmt::PutStatic { value, .. } if is_null_expr(value)))
}

/// Detect encapsulated static intern tables (such as `JagString.internTable` in rev 400–540) and
/// their pure static literal factories (such as `JagString.fromLiteral`).
///
/// A static reference field `F` qualifies when:
/// 1. `F` is not initialized to a non-null value in `<clinit>` or `hoisted_field_inits`.
/// 2. Outside pure shutdown null-out helpers, every read and write of `F` occurs in a single
///    non-static, non-async, non-native method `M` on class `C` returning `C` (with only primitive
///    parameters, if any).
/// 3. Inside `M`, `F` is the sole static field accessed, is only written with `new Table(consts...)`,
///    is null-checked, never escapes `M`, and every transitive callee of `M` is static-free and
///    non-async/non-native/non-callback.
/// 4. `M` has at least one caller, and every caller `Factory` is a static method returning `C`
///    whose parameters are `java/lang/String` plus optional primitives, reads/writes zero static
///    fields directly, and whose other transitive callees are static-free (so `Factory` can only
///    invoke `M` on freshly allocated `C` instances).
pub(crate) fn find_intern_caches(
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
    internal_classes: &BTreeSet<String>,
    async_methods: &BTreeSet<MethodKey>,
    hoisted_field_inits: &HashMap<StaticFieldKey, IrExpr>,
) -> InternCaches {
    let mut method_index: HashMap<MethodKey, &IrMethod> = HashMap::new();
    let mut methods_by_sig: HashMap<(&str, &str), Vec<&IrMethod>> = HashMap::new();
    let mut native_methods: HashSet<MethodKey> = HashSet::new();
    let mut nullout_methods: HashSet<MethodKey> = HashSet::new();
    for (cf, irs) in classes.iter().zip(methods) {
        for m in &cf.methods {
            if m.access_flags.is_native() {
                native_methods.insert((
                    cf.this_class.clone(),
                    m.name.clone(),
                    m.descriptor.clone(),
                ));
            }
        }
        for ir in irs {
            let mk = (
                cf.this_class.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            if is_nullout_helper(ir) {
                nullout_methods.insert(mk.clone());
            }
            method_index.insert(mk, ir);
            if !ir.is_static && ir.method_name != "<init>" {
                methods_by_sig
                    .entry((ir.method_name.as_str(), ir.descriptor.as_str()))
                    .or_default()
                    .push(ir);
            }
        }
    }

    // Build ancestor closure for sound virtual/interface dispatch.
    let iface_map: HashMap<&str, &[String]> = classes
        .iter()
        .map(|c| (c.this_class.as_str(), c.interfaces.as_slice()))
        .collect();
    let mut ancestors_of: HashMap<&str, HashSet<String>> = HashMap::new();
    for cf in classes {
        let mut ancs = HashSet::new();
        let mut stack = vec![cf.this_class.clone()];
        while let Some(cur) = stack.pop() {
            if !ancs.insert(cur.clone()) {
                continue;
            }
            if let Some(sup) = hierarchy.superclass(&cur) {
                stack.push(sup.to_string());
            }
            if let Some(ifaces) = iface_map.get(cur.as_str()) {
                for iface in *ifaces {
                    stack.push(iface.clone());
                }
            }
        }
        ancestors_of.insert(cf.this_class.as_str(), ancs);
    }

    // Map each static field to the set of non-nullout methods that read or write it.
    let mut field_accessors: HashMap<StaticFieldKey, HashSet<MethodKey>> = HashMap::new();
    let mut method_static_fields: HashMap<MethodKey, HashSet<StaticFieldKey>> = HashMap::new();
    for ir in methods.iter().flatten() {
        let mk = (
            ir.class_name.clone(),
            ir.method_name.clone(),
            ir.descriptor.clone(),
        );
        let is_nullout = nullout_methods.contains(&mk);
        let is_clinit = ir.method_name == "<clinit>";
        let mut fields = HashSet::new();
        visit_static_accesses(ir, |field, write| {
            let owner = hierarchy
                .declaring_field_owner(field)
                .unwrap_or(&field.owner);
            let fk = (
                owner.to_owned(),
                field.name.clone(),
                field.descriptor.clone(),
            );
            fields.insert(fk.clone());
            if !is_nullout {
                // Ignore `PutStatic(F, Null)` in `F`'s own `<clinit>` (redundant default init).
                let redundant_clinit_null = is_clinit
                    && write
                    && owner == ir.class_name
                    && ir.blocks.iter().flat_map(|b| &b.stmts).all(|s| match s {
                        IrStmt::PutStatic { field: f, value } if f == field => is_null_expr(value),
                        _ => true,
                    });
                if !redundant_clinit_null {
                    field_accessors.entry(fk).or_default().insert(mk.clone());
                }
            }
        });
        if !fields.is_empty() {
            method_static_fields.insert(mk, fields);
        }
    }

    // Precompute direct call lists for every method to check callers and transitive callees.
    let mut direct_calls_by_method: HashMap<MethodKey, Vec<(InvokeKind, String, String, String)>> =
        HashMap::new();
    for ir in methods.iter().flatten() {
        let mk = (
            ir.class_name.clone(),
            ir.method_name.clone(),
            ir.descriptor.clone(),
        );
        let mut calls = Vec::new();
        crate::collect_method_direct_calls(ir, &mut calls);
        direct_calls_by_method.insert(mk, calls);
    }

    let resolve_targets =
        |kind: InvokeKind, owner: &str, name: &str, desc: &str| -> Vec<MethodKey> {
            let mut out = Vec::new();
            match kind {
                InvokeKind::Static | InvokeKind::Special => {
                    let mut cur = Some(owner);
                    while let Some(c) = cur {
                        let target = (c.to_string(), name.to_string(), desc.to_string());
                        if method_index.contains_key(&target) {
                            out.push(target);
                            break;
                        }
                        cur = hierarchy.superclass(c);
                    }
                }
                InvokeKind::Virtual | InvokeKind::Interface => {
                    if let Some(impls) = methods_by_sig.get(&(name, desc)) {
                        for impl_ir in impls {
                            let matches = impl_ir.class_name == owner
                                || ancestors_of
                                    .get(impl_ir.class_name.as_str())
                                    .is_some_and(|ancs| ancs.contains(owner))
                                || ancestors_of
                                    .get(owner)
                                    .is_some_and(|ancs| ancs.contains(&impl_ir.class_name));
                            if matches {
                                out.push((
                                    impl_ir.class_name.clone(),
                                    impl_ir.method_name.clone(),
                                    impl_ir.descriptor.clone(),
                                ));
                            }
                        }
                    }
                }
            }
            out
        };

    // Helper: check that all transitive callees starting from `seeds` (skipping `skip_method`, if
    // any, and rejecting recursion back into `forbid_method`) are static-free, sync, non-native,
    // and callback-free.
    let callees_static_free = |seeds: &[(InvokeKind, String, String, String)],
                               forbid_method: Option<&MethodKey>,
                               skip_method: Option<&MethodKey>|
     -> bool {
        let mut visited: HashSet<MethodKey> = HashSet::new();
        let mut q: VecDeque<MethodKey> = VecDeque::new();
        for (kind, owner, name, desc) in seeds {
            if !internal_classes.contains(owner) {
                if crate::invokes_jdk_callback(owner, name, desc) {
                    return false;
                }
                continue;
            }
            for target in resolve_targets(*kind, owner, name, desc) {
                if skip_method == Some(&target) {
                    continue;
                }
                if forbid_method == Some(&target) {
                    return false;
                }
                if visited.insert(target.clone()) {
                    q.push_back(target);
                }
            }
        }
        while let Some(mk) = q.pop_front() {
            if async_methods.contains(&mk)
                || native_methods.contains(&mk)
                || method_static_fields.contains_key(&mk)
            {
                return false;
            }
            if let Some(calls) = direct_calls_by_method.get(&mk) {
                for (kind, owner, name, desc) in calls {
                    if !internal_classes.contains(owner) {
                        if crate::invokes_jdk_callback(owner, name, desc) {
                            return false;
                        }
                        continue;
                    }
                    for target in resolve_targets(*kind, owner, name, desc) {
                        if forbid_method == Some(&target) {
                            return false;
                        }
                        if visited.insert(target.clone()) {
                            q.push_back(target);
                        }
                    }
                }
            }
        }
        true
    };

    let mut result = InternCaches::default();

    for (fk, accessors) in &field_accessors {
        if accessors.len() != 1 {
            continue;
        }
        if !fk.2.starts_with('L') || !fk.2.ends_with(';') {
            continue;
        }
        let table_cls = &fk.2[1..fk.2.len() - 1];
        if !internal_classes.contains(table_cls) {
            continue;
        }
        if hoisted_field_inits
            .get(fk)
            .is_some_and(|e| !is_null_expr(e))
        {
            continue;
        }
        let mk = accessors.iter().next().unwrap();
        let Some(&intern_ir) = method_index.get(mk) else {
            continue;
        };
        if intern_ir.is_static
            || intern_ir.method_name == "<init>"
            || async_methods.contains(mk)
            || native_methods.contains(mk)
        {
            continue;
        }
        // `M` must return its own class and take only primitive parameters (if any).
        let Ok(parsed_m) = parse_method_descriptor(&intern_ir.descriptor) else {
            continue;
        };
        if !matches!(&parsed_m.ret, ReturnType::Type(FieldType::Object(r)) if r == &intern_ir.class_name)
        {
            continue;
        }
        if !parsed_m
            .params
            .iter()
            .all(|p| matches!(p, FieldType::Base(_)))
        {
            continue;
        }
        // `F` must be the ONLY static field accessed by `M`.
        if method_static_fields.get(mk).is_none_or(|fs| fs.len() != 1) {
            continue;
        }
        if !intern_table_usage_valid(intern_ir, fk, table_cls, hierarchy) {
            continue;
        }
        // Every transitive callee of `M` must be static-free and non-recursive on `M`.
        let m_calls = direct_calls_by_method
            .get(mk)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        if !callees_static_free(m_calls, Some(mk), None) {
            continue;
        }

        // Find every caller of `M` across the entire JAR; every caller must be a static
        // `Factory(String, ...primitives) -> C` with zero static accesses of its own.
        let mut callers: Vec<MethodKey> = Vec::new();
        let mut all_callers_are_factories = true;
        for (caller_mk, calls) in &direct_calls_by_method {
            let calls_m = calls.iter().any(|(kind, owner, name, desc)| {
                !matches!(kind, InvokeKind::Static)
                    && internal_classes.contains(owner)
                    && resolve_targets(*kind, owner, name, desc)
                        .iter()
                        .any(|t| t == mk)
            });
            if !calls_m {
                continue;
            }
            let Some(&caller_ir) = method_index.get(caller_mk) else {
                all_callers_are_factories = false;
                break;
            };
            if !caller_ir.is_static
                || caller_ir.method_name == "<clinit>"
                || async_methods.contains(caller_mk)
                || native_methods.contains(caller_mk)
                || method_static_fields.contains_key(caller_mk)
            {
                all_callers_are_factories = false;
                break;
            }
            let Ok(parsed_f) = parse_method_descriptor(&caller_ir.descriptor) else {
                all_callers_are_factories = false;
                break;
            };
            let ret_ok = matches!(
                &parsed_f.ret,
                ReturnType::Type(FieldType::Object(r)) if r == &intern_ir.class_name
            );
            let mut has_string = false;
            let params_ok = parsed_f.params.iter().all(|p| match p {
                FieldType::Object(cls) if cls == "java/lang/String" => {
                    has_string = true;
                    true
                }
                FieldType::Base(_) => true,
                _ => false,
            });
            if !ret_ok || !has_string || !params_ok {
                all_callers_are_factories = false;
                break;
            }
            if !callees_static_free(calls, Some(caller_mk), Some(mk)) {
                all_callers_are_factories = false;
                break;
            }
            callers.push(caller_mk.clone());
        }
        if callers.is_empty() || !all_callers_are_factories {
            continue;
        }

        result.cache_fields.insert(fk.clone());
        result.factories.extend(callers);
    }

    result
}

fn matches_static_key(
    field: &MemberRef,
    target: &StaticFieldKey,
    hierarchy: &ClassHierarchy,
) -> bool {
    let owner = hierarchy
        .declaring_field_owner(field)
        .unwrap_or(&field.owner);
    owner == target.0 && field.name == target.1 && field.descriptor == target.2
}

/// Verifies that inside `intern_ir`, static field `fk` is only lazily allocated with
/// `new table_cls(const_args...)`, null-checked, and invoked as a receiver without escaping.
fn intern_table_usage_valid(
    intern_ir: &IrMethod,
    fk: &StaticFieldKey,
    table_cls: &str,
    hierarchy: &ClassHierarchy,
) -> bool {
    let mut saw_lazy_alloc = false;
    let mut saw_null_check = false;
    let mut alias_temps: HashSet<u32> = HashSet::new();
    let mut alias_locals: HashSet<u16> = HashSet::new();

    // Collect any temps/locals assigned directly from `GetStatic(fk)`.
    let mut changed = true;
    while changed {
        changed = false;
        for b in &intern_ir.blocks {
            for s in &b.stmts {
                let rhs = match s {
                    IrStmt::AssignTemp { id, value, .. } => {
                        let is_alias = match value {
                            IrExpr::GetStatic { field, .. } => {
                                matches_static_key(field, fk, hierarchy)
                            }
                            IrExpr::Temp(tid, _) => alias_temps.contains(tid),
                            IrExpr::Local(l, _) => alias_locals.contains(&l.slot),
                            _ => false,
                        };
                        if is_alias && alias_temps.insert(*id) {
                            changed = true;
                        }
                        None
                    }
                    IrStmt::AssignLocal { dst, value, .. } => {
                        let is_alias = match value {
                            IrExpr::GetStatic { field, .. } => {
                                matches_static_key(field, fk, hierarchy)
                            }
                            IrExpr::Temp(tid, _) => alias_temps.contains(tid),
                            IrExpr::Local(l, _) => alias_locals.contains(&l.slot),
                            _ => false,
                        };
                        if is_alias && alias_locals.insert(dst.slot) {
                            changed = true;
                        }
                        None
                    }
                    _ => Some(()),
                };
                let _ = rhs;
            }
        }
    }

    let is_table_ref = |e: &IrExpr| -> bool {
        match e {
            IrExpr::GetStatic { field, .. } => matches_static_key(field, fk, hierarchy),
            IrExpr::Temp(tid, _) => alias_temps.contains(tid),
            IrExpr::Local(l, _) => alias_locals.contains(&l.slot),
            _ => false,
        }
    };

    // Returns false if `e` uses the intern table anywhere other than as an `Invoke` receiver.
    fn expr_clean(
        e: &IrExpr,
        is_table_ref: &dyn Fn(&IrExpr) -> bool,
        allow_root_table: bool,
    ) -> bool {
        if is_table_ref(e) {
            return allow_root_table;
        }
        match e {
            IrExpr::Invoke { receiver, args, .. } => {
                if let Some(r) = receiver
                    && !expr_clean(r, is_table_ref, true)
                {
                    return false;
                }
                args.iter().all(|a| expr_clean(a, is_table_ref, false))
            }
            _ => crate::fields::children(e)
                .into_iter()
                .all(|c| expr_clean(c, is_table_ref, false)),
        }
    }

    fn cond_clean(
        c: &IrCondition,
        is_table_ref: &dyn Fn(&IrExpr) -> bool,
        saw_null_check: &mut bool,
    ) -> bool {
        match c {
            IrCondition::IsNull { expr, .. } => {
                if is_table_ref(expr) {
                    *saw_null_check = true;
                    true
                } else {
                    expr_clean(expr, is_table_ref, false)
                }
            }
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                expr_clean(lhs, is_table_ref, false) && expr_clean(rhs, is_table_ref, false)
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                cond_clean(a, is_table_ref, saw_null_check)
                    && cond_clean(b, is_table_ref, saw_null_check)
            }
        }
    }

    for b in &intern_ir.blocks {
        for s in &b.stmts {
            match s {
                IrStmt::PutStatic { field, value } => {
                    if !matches_static_key(field, fk, hierarchy) {
                        return false;
                    }
                    let IrExpr::NewObject { class, args, .. } = value else {
                        return false;
                    };
                    if class != table_cls || !args.iter().all(is_pure_const) {
                        return false;
                    }
                    saw_lazy_alloc = true;
                }
                IrStmt::AssignTemp { value, .. } | IrStmt::AssignLocal { value, .. } => {
                    if !is_table_ref(value) && !expr_clean(value, &is_table_ref, false) {
                        return false;
                    }
                }
                _ => {
                    for e in stmt_exprs(s) {
                        if !expr_clean(e, &is_table_ref, false) {
                            return false;
                        }
                    }
                }
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => {
                if !cond_clean(cond, &is_table_ref, &mut saw_null_check) {
                    return false;
                }
            }
            _ => {
                for e in term_exprs(&b.terminator) {
                    if !expr_clean(e, &is_table_ref, false) {
                        return false;
                    }
                }
            }
        }
    }

    saw_lazy_alloc && saw_null_check
}

/// Index accesses to statics that can change after their declaring class initializes.
/// An initializer that reads or writes one on another class must observe first-use order.
pub(crate) fn mutable_static_accesses(
    methods: &[Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
    ignored_fields: &HashSet<StaticFieldKey>,
) -> HashMap<MethodKey, HashSet<String>> {
    let mut writes = HashSet::new();
    for m in methods.iter().flatten() {
        // Pure shutdown cleanup helpers (`static void clear() { F = null; ... }`) only run on
        // applet teardown and must not make immutable `<clinit>` tables look mutable at boot.
        if is_nullout_helper(m) {
            continue;
        }
        visit_static_accesses(m, |field, write| {
            if write {
                let owner = hierarchy
                    .declaring_field_owner(field)
                    .unwrap_or(&field.owner);
                if m.method_name != "<clinit>" || owner != m.class_name {
                    let key = (
                        owner.to_owned(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    if !ignored_fields.contains(&key) {
                        writes.insert(key);
                    }
                }
            }
        });
    }
    let written: HashSet<_> = writes
        .iter()
        .map(|(o, n, d)| (o.as_str(), n.as_str(), d.as_str()))
        .collect();
    let mut accesses = HashMap::new();
    for m in methods.iter().flatten() {
        let mut owners = HashSet::new();
        visit_static_accesses(m, |field, _| {
            let owner = hierarchy
                .declaring_field_owner(field)
                .unwrap_or(&field.owner);
            if (m.method_name != "<clinit>" || owner != m.class_name)
                && written.contains(&(owner, field.name.as_str(), field.descriptor.as_str()))
                && !owners.contains(owner)
            {
                owners.insert(owner.to_owned());
            }
        });
        if !owners.is_empty() {
            accesses.insert(
                (
                    m.class_name.clone(),
                    m.method_name.clone(),
                    m.descriptor.clone(),
                ),
                owners,
            );
        }
    }
    accesses
}

fn visit_static_accesses(method: &IrMethod, mut visit: impl FnMut(&MemberRef, bool)) {
    for block in &method.blocks {
        for stmt in &block.stmts {
            if let IrStmt::PutStatic { field, .. } = stmt {
                visit(field, true);
            }
        }
        for expr in block
            .stmts
            .iter()
            .flat_map(stmt_exprs)
            .chain(term_exprs(&block.terminator))
        {
            lazarus_ir::temps::visit_exprs_pub(expr, &mut |e| match e {
                IrExpr::GetStatic { field, .. } => visit(field, false),
                IrExpr::PostIncStatic { field, .. } => visit(field, true),
                _ => {}
            });
        }
    }
}
