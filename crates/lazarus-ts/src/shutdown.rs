//! Inline the static reference clears reached through the applet's destroy callback.

use std::collections::{BTreeSet, HashMap, HashSet};

use lazarus_classfile::{AccessFlags, ClassFile, ConstantPoolEntry, Instruction, MemberRef};
use lazarus_ir::{InvokeKind, IrExpr, IrMethod, IrStmt, IrTerminator, IrType, MethodKey};
use lazarus_mapping::{MappingSet, NameResolver};

use crate::{collect_jni_classes, collect_reflect_method_names};

mod lifetime;

pub(super) struct Registrations<'a> {
    pub jni_classes: &'a BTreeSet<String>,
    pub reflection_classes: &'a BTreeSet<String>,
    pub reflection_methods: &'a BTreeSet<String>,
}

impl Registrations<'_> {
    fn exposes(&self, class: &str, method: &str) -> bool {
        // Class.describe also registers fields and supertypes. Its named method hooks can
        // invoke a static helper. JNI can look one up by its JVM name and descriptor.
        self.jni_classes.contains(class)
            || (self.reflection_classes.contains(class) && self.reflection_methods.contains(method))
    }
}

/// Static relocation keeps a method's original provenance on both resolver entries. Capture
/// externally callable declarations while JVM names and constant pools still belong together.
#[derive(Default)]
pub(super) struct ExposedOrigins {
    registered: HashSet<String>,
    callable: HashSet<String>,
}

pub(super) fn exposed_origins(
    classes: &[ClassFile],
    resolver: &NameResolver,
    mappings: &MappingSet,
    reflection_classes: &BTreeSet<String>,
) -> ExposedOrigins {
    let registry = Registrations {
        jni_classes: &collect_jni_classes(classes, resolver),
        reflection_classes,
        reflection_methods: &collect_reflect_method_names(classes),
    };
    let mut exposed = ExposedOrigins::default();
    for cf in classes {
        for m in &cf.methods {
            let Some(rm) = resolver.resolve_method(&cf.this_class, &m.name, &m.descriptor) else {
                continue;
            };
            let reflected = registry.reflection_classes.contains(&cf.this_class)
                && registry.reflection_methods.contains(&m.name);
            let bound = mappings
                .classes
                .get(&cf.this_class)
                .is_some_and(|c| c.jni.contains_key(&(m.name.clone(), m.descriptor.clone())));
            if reflected || bound {
                exposed.callable.insert(rm.provenance.clone());
            }
            if m.access_flags.is_static() && (registry.exposes(&cf.this_class, &m.name) || bound) {
                exposed.registered.insert(rm.provenance.clone());
            }
        }
        for entry in &cf.constant_pool.entries {
            if let ConstantPoolEntry::MethodHandle {
                reference_kind: 5..=9,
                reference_index,
            } = entry
                && let Ok(m) = cf.constant_pool.method_ref(*reference_index)
                && let Some(rm) = resolver.resolve_method(&m.owner, &m.name, &m.descriptor)
            {
                exposed.callable.insert(rm.provenance.clone());
                exposed.registered.insert(rm.provenance.clone());
            }
        }
    }
    exposed
}

pub(super) fn is_null(value: &IrExpr) -> bool {
    matches!(value, IrExpr::Null)
        || matches!(value, IrExpr::CheckCast { expr, .. } if matches!(expr.as_ref(), IrExpr::Null))
}

fn cleared_field(stmt: &IrStmt) -> Option<&MemberRef> {
    match stmt {
        IrStmt::PutStatic { field, value }
            if field.descriptor.starts_with(['L', '[']) && is_null(value) =>
        {
            Some(field)
        }
        _ => None,
    }
}

fn static_target(
    resolver: &NameResolver,
    owner: &str,
    name: &str,
    desc: &str,
) -> Option<MethodKey> {
    let mut k = (owner.to_owned(), name.to_owned(), desc.to_owned());
    if let Some(m) = resolver.methods.get(&k) {
        return m.is_static.then_some(k);
    }
    // A class inherits its superclass's static methods. Interface statics are declared
    // directly on the interface named at the call site.
    for parent in resolver.superclass_chain(owner) {
        k.0 = parent;
        if let Some(m) = resolver.methods.get(&k) {
            return m.is_static.then_some(k);
        }
    }
    None
}

fn static_call(stmt: &IrStmt, resolver: &NameResolver) -> Option<MethodKey> {
    let IrStmt::Expr(IrExpr::Invoke {
        kind: InvokeKind::Static,
        method,
        receiver: None,
        args,
        ret_ty: IrType::Void,
    }) = stmt
    else {
        return None;
    };
    // A dummy argument may still run code, throw, or initialize a class at the call site.
    if !args.iter().all(|a| {
        matches!(
            a,
            IrExpr::IntConst(_)
                | IrExpr::LongConst(_)
                | IrExpr::FloatConst(_)
                | IrExpr::DoubleConst(_)
                | IrExpr::Null
                | IrExpr::Local(..)
                | IrExpr::Temp(..)
                | IrExpr::StackReg(..)
        )
    }) {
        return None;
    }
    static_target(resolver, &method.owner, &method.name, &method.descriptor)
}

fn shutdown_methods(
    applet: &str,
    methods: &[Vec<IrMethod>],
    positions: &HashMap<MethodKey, (usize, usize)>,
    resolver: &NameResolver,
) -> BTreeSet<(usize, usize)> {
    // JVM virtual dispatch checks the concrete class and its superclasses before interfaces.
    let implementation = |owner: &str, name: &str, desc: &str| {
        std::iter::once(owner.to_owned())
            .chain(resolver.superclass_chain(owner))
            .find_map(|class| {
                positions
                    .get(&(class, name.to_owned(), desc.to_owned()))
                    .copied()
            })
    };
    let mut work: Vec<_> = implementation(applet, "destroy", "()V")
        .into_iter()
        .collect();
    let mut reachable = BTreeSet::new();
    while let Some((ci, mi)) = work.pop() {
        let ir = &methods[ci][mi];
        if ir.is_static || !reachable.insert((ci, mi)) {
            continue;
        }
        // Follow void calls on this same applet. Virtual calls go to its concrete override,
        // whereas invokespecial binds to the named superclass or private implementation.
        for stmt in ir.blocks.iter().flat_map(|b| &b.stmts) {
            if let IrStmt::Expr(IrExpr::Invoke {
                kind,
                method,
                receiver,
                ret_ty: IrType::Void,
                ..
            }) = stmt
                && matches!(receiver.as_deref(), Some(IrExpr::This(_)))
                && !method.name.starts_with('<')
            {
                let owner = if *kind == InvokeKind::Special {
                    &method.owner
                } else {
                    applet
                };
                if let Some(next) = implementation(owner, &method.name, &method.descriptor) {
                    work.push(next);
                }
            }
        }
    }
    reachable
}

enum Action {
    Clear(MemberRef),
    Call(MethodKey),
}

/// Expand only when every path through the static helper is a straight-line sequence of
/// reference clears. The explicit stack preserves order even for deeply nested dispatchers.
fn expand<'a>(
    first: &'a MethodKey,
    helpers: &'a HashMap<MethodKey, Vec<Action>>,
) -> Option<(Vec<IrStmt>, HashSet<&'a MethodKey>)> {
    let mut seen = HashSet::from([first]);
    let mut work: Vec<_> = helpers.get(first)?.iter().rev().collect();
    let mut writes = Vec::new();
    while let Some(action) = work.pop() {
        match action {
            Action::Clear(field) => writes.push(IrStmt::PutStatic {
                field: field.clone(),
                value: IrExpr::Null,
            }),
            Action::Call(target) => {
                if !seen.insert(target) {
                    return None;
                }
                work.extend(helpers.get(target)?.iter().rev());
            }
        }
    }
    (!writes.is_empty()).then_some((writes, seen))
}

#[derive(Default)]
pub(super) struct Inlined {
    pub helpers: usize,
    pub writes: usize,
    pub removed: usize,
    pub shutdown_only_arrays: HashSet<crate::fields::FieldKey>,
}

pub(super) struct Constraints<'a> {
    pub lazy_init: &'a BTreeSet<String>,
    pub async_methods: &'a BTreeSet<MethodKey>,
    pub exposed_origins: &'a ExposedOrigins,
    pub registry: Registrations<'a>,
}

pub(super) fn inline(
    classes: &mut [ClassFile],
    methods: &mut [Vec<IrMethod>],
    resolver: &mut NameResolver,
    applet: &str,
    constraints: Constraints<'_>,
) -> Inlined {
    let mut result = Inlined::default();
    let mut positions = HashMap::new();
    let mut helpers = HashMap::new();
    for (ci, (cf, irs)) in classes.iter().zip(methods.iter()).enumerate() {
        for (mi, (m, ir)) in cf.methods.iter().zip(irs).enumerate() {
            let mk = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
            positions.insert(mk.clone(), (ci, mi));
            let [b] = ir.blocks.as_slice() else { continue };
            if !ir.is_static
                || m.name.starts_with('<')
                || m.access_flags
                    .has(AccessFlags::SUPER_OR_SYNCHRONIZED | AccessFlags::NATIVE)
                || constraints.async_methods.contains(&mk)
                || !matches!(b.terminator, IrTerminator::Return(None))
                || !b.exception_edges.is_empty()
                || b.is_handler_entry
                || b.stmts.is_empty()
                || m.code.as_ref().is_none_or(|code| {
                    code.instructions.iter().any(|i| {
                        matches!(i.op, Instruction::MonitorEnter | Instruction::MonitorExit)
                    })
                })
            {
                continue;
            }
            // Invoking the helper runs its lazy initializer before the first write. A putstatic
            // to its own declared field at that same point carries the same initialization guard.
            if constraints.lazy_init.contains(&cf.this_class)
                && !b.stmts.first().and_then(cleared_field).is_some_and(|f| {
                    f.owner == cf.this_class
                        && resolver.fields.contains_key(&(
                            f.owner.clone(),
                            f.name.clone(),
                            f.descriptor.clone(),
                        ))
                })
            {
                continue;
            }
            let actions: Option<Vec<_>> = b
                .stmts
                .iter()
                .filter(|s| !matches!(s, IrStmt::Expr(e) if is_null(e)))
                .map(|s| {
                    if let Some(f) = cleared_field(s) {
                        resolver.resolve_field(&f.owner, &f.name, &f.descriptor)?;
                        Some(Action::Clear(f.clone()))
                    } else {
                        static_call(s, resolver).map(Action::Call)
                    }
                })
                .collect();
            if let Some(actions) = actions
                && !actions.is_empty()
            {
                helpers.insert(mk, actions);
            }
        }
    }
    let reachable = shutdown_methods(applet, methods, &positions, resolver);
    if reachable.is_empty() {
        return result;
    }
    result.shutdown_only_arrays = lifetime::shutdown_only_arrays(
        applet,
        classes,
        methods,
        resolver,
        &positions,
        &reachable,
        &constraints,
    );
    if helpers.is_empty() {
        return result;
    }

    // Count calls throughout the JAR, including inherited static references and calls in
    // expressions. A shared cache reset must keep its ordinary callers and implementation.
    let mut counts = HashMap::<MethodKey, usize>::new();
    let mut calls = Vec::new();
    for ir in methods.iter().flatten() {
        crate::collect_method_direct_calls(ir, &mut calls);
        for (kind, c, n, d) in calls.drain(..) {
            if kind == InvokeKind::Static
                && let Some(mk) = static_target(resolver, &c, &n, &d)
                && helpers.contains_key(&mk)
            {
                *counts.entry(mk).or_default() += 1;
            }
        }
    }
    helpers.retain(|k, _| counts.get(k) == Some(&1));
    let mut remove = HashSet::new();
    for (ci, mi) in reachable {
        let ir = &mut methods[ci][mi];
        let mut replacements = Vec::new();
        let mut used = HashSet::new();
        for (bi, b) in ir.blocks.iter().enumerate() {
            for (si, s) in b.stmts.iter().enumerate() {
                if let Some(target) = static_call(s, resolver)
                    && let Some((writes, callees)) = expand(&target, &helpers)
                    // The emitter guards foreign putstatics, but omits the guard on its own class.
                    && !(constraints.lazy_init.contains(&ir.class_name)
                        && callees.iter().any(|k| k.0 == ir.class_name))
                {
                    used.extend(callees.into_iter().cloned());
                    replacements.push((bi, si, writes));
                }
            }
        }
        // A group of distinct cleanup helpers is evidence of a dispatcher. An isolated
        // call to a cache's clear operation remains idiomatic on its own.
        if used.len() < 2 {
            continue;
        }
        result.helpers += used.len();
        for (bi, si, writes) in replacements.into_iter().rev() {
            result.writes += writes.len();
            ir.blocks[bi].stmts.splice(si..=si, writes);
        }
        remove.extend(used);
    }

    // Keep any entry point visible to reflection or JNI, along with the helpers it still
    // calls. The shutdown site can still inline its writes.
    let mut keep: Vec<_> = remove
        .iter()
        .filter(|k| {
            constraints.registry.exposes(&k.0, &k.1)
                || constraints
                    .exposed_origins
                    .registered
                    .contains(&resolver.methods[*k].provenance)
        })
        .cloned()
        .collect();
    while let Some(k) = keep.pop() {
        if remove.remove(&k) {
            keep.extend(helpers[&k].iter().filter_map(|a| match a {
                Action::Call(k) => Some(k.clone()),
                _ => None,
            }));
        }
    }
    if !remove.is_empty() {
        result.removed = remove.len();
        let origins: HashSet<_> = remove
            .iter()
            .map(|k| resolver.methods[k].provenance.clone())
            .collect();
        for (cf, irs) in classes.iter_mut().zip(methods) {
            irs.retain(|ir| {
                !remove.contains(&(
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                ))
            });
            cf.methods.retain(|m| {
                !remove.contains(&(cf.this_class.clone(), m.name.clone(), m.descriptor.clone()))
            });
        }
        resolver
            .methods
            .retain(|_, m| !origins.contains(&m.provenance));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn method(name: &str) -> MethodKey {
        ("Holder".into(), name.into(), "()V".into())
    }

    fn clear(name: &str) -> Action {
        Action::Clear(MemberRef {
            owner: "Data".into(),
            name: name.into(),
            descriptor: "[I".into(),
            is_interface: false,
        })
    }

    #[test]
    fn field_metadata_does_not_register_every_cleanup_method() {
        let registry = Registrations {
            jni_classes: &BTreeSet::from(["Native".into()]),
            reflection_classes: &BTreeSet::from(["Holder".into()]),
            reflection_methods: &BTreeSet::from(["reflectedReset".into()]),
        };
        assert!(!registry.exposes("Holder", "h"));
        assert!(registry.exposes("Holder", "reflectedReset"));
        assert!(!registry.exposes("Other", "reflectedReset"));
        assert!(registry.exposes("Native", "h"));
    }

    #[test]
    fn nested_calls_preserve_order_and_repeated_field_writes() {
        let group = method("group");
        let leaf = method("leaf");
        let helpers = HashMap::from([
            (
                group.clone(),
                vec![clear("a"), Action::Call(leaf.clone()), clear("a")],
            ),
            (leaf, vec![clear("b"), clear("c")]),
        ]);
        let (writes, visited) = expand(&group, &helpers).unwrap();
        let names: Vec<_> = writes
            .iter()
            .map(|s| cleared_field(s).unwrap().name.as_str())
            .collect();
        assert_eq!(names, ["a", "b", "c", "a"]);
        assert_eq!(visited.len(), 2);
    }

    #[test]
    fn unresolved_or_recursive_call_keeps_the_entire_helper() {
        let group = method("group");
        let child = method("child");
        let mut helpers =
            HashMap::from([(group.clone(), vec![clear("a"), Action::Call(child.clone())])]);
        assert!(expand(&group, &helpers).is_none());
        helpers.insert(child, vec![Action::Call(group.clone())]);
        assert!(expand(&group, &helpers).is_none());
    }

    #[test]
    fn reference_cast_of_null_still_clears_a_field() {
        let cast = |value| IrExpr::CheckCast {
            expr: Box::new(value),
            target: IrType::Ref("Buffer".into()),
        };
        assert!(is_null(&cast(IrExpr::Null)));
        assert!(!is_null(&cast(IrExpr::Alloc("Buffer".into()))));
    }

    #[test]
    fn follows_calls_on_the_destroyed_applet_by_identity() {
        let call = |name: &str, receiver| {
            IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Virtual,
                method: MemberRef {
                    owner: "q".into(),
                    name: name.into(),
                    descriptor: "()V".into(),
                    is_interface: false,
                },
                receiver: Some(Box::new(receiver)),
                args: vec![],
                ret_ty: IrType::Void,
            })
        };
        let body = |name: &str, stmts| IrMethod {
            class_name: "q".into(),
            method_name: name.into(),
            descriptor: "()V".into(),
            is_static: false,
            params: vec![],
            return_type: lazarus_classfile::ReturnType::Void,
            blocks: vec![lazarus_ir::IrBlock {
                id: 0,
                start_pc: 0,
                stmts,
                terminator: IrTerminator::Return(None),
                exception_edges: vec![],
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: Default::default(),
            stack_regs: Default::default(),
            slot_names: Default::default(),
            slot_origins: Default::default(),
        };
        let methods = vec![vec![
            body(
                "destroy",
                vec![
                    call("b", IrExpr::This("q".into())),
                    call(
                        "releaseStatics",
                        IrExpr::NewObject {
                            class: "q".into(),
                            ctor_desc: "()V".into(),
                            args: vec![],
                        },
                    ),
                ],
            ),
            body("b", vec![call("b", IrExpr::This("q".into()))]),
            body("releaseStatics", vec![]),
            body("shutdown", vec![]),
        ]];
        let positions = methods[0]
            .iter()
            .enumerate()
            .map(|(i, ir)| {
                (
                    (
                        ir.class_name.clone(),
                        ir.method_name.clone(),
                        ir.descriptor.clone(),
                    ),
                    (0, i),
                )
            })
            .collect();
        let reachable = shutdown_methods("q", &methods, &positions, &NameResolver::default());
        assert_eq!(reachable, BTreeSet::from([(0, 0), (0, 1)]));
    }
}
