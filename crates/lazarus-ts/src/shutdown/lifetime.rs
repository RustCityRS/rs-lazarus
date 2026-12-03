//! Identify arrays whose only null writes belong to the applet's terminal teardown.

use super::*;
use crate::fields::FieldKey;
use lazarus_ir::{CmpOp, IrCondition};

type Position = (usize, usize);

fn tested_flags(ir: &IrMethod) -> HashSet<FieldKey> {
    ir.blocks
        .iter()
        .filter(|b| matches!(b.terminator, IrTerminator::CondBranch { .. }))
        .flat_map(|b| crate::fields::term_exprs(&b.terminator))
        .filter_map(|e| match e {
            IrExpr::GetStatic { field, .. } if field.descriptor == "Z" => Some((
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            )),
            _ => None,
        })
        .collect()
}

fn is_flag(field: &MemberRef, flag: &FieldKey) -> bool {
    field.owner == flag.0 && field.name == flag.1 && field.descriptor == flag.2
}

/// Whether a set flag forces a branch, even if the other half of a short-circuit test is unknown.
fn implies(cond: &IrCondition, outcome: bool, flag: &FieldKey) -> bool {
    match cond {
        IrCondition::Or(a, b) if outcome => implies(a, true, flag) || implies(b, true, flag),
        IrCondition::And(a, b) if !outcome => implies(a, false, flag) || implies(b, false, flag),
        IrCondition::Or(a, b) | IrCondition::And(a, b) => {
            implies(a, outcome, flag) && implies(b, outcome, flag)
        }
        IrCondition::IntCmp { op, lhs, rhs } => {
            let (field, n) = match (lhs, rhs) {
                (IrExpr::GetStatic { field, .. }, IrExpr::IntConst(n @ (0 | 1)))
                | (IrExpr::IntConst(n @ (0 | 1)), IrExpr::GetStatic { field, .. }) => (field, *n),
                _ => return false,
            };
            let when_set = match op {
                CmpOp::Eq => n == 1,
                CmpOp::Ne => n == 0,
                _ => return false,
            };
            is_flag(field, flag) && when_set == outcome
        }
        _ => false,
    }
}

/// When already stopped, start and destroy must return without doing work. The common shutdown
/// delegate must either return without doing work or set the stop flag before its first effect.
fn guarded_before_work(ir: &IrMethod, flag: &FieldKey, already_set: bool) -> bool {
    let simple = |e: &IrExpr| {
        e.is_pure_atom()
            || matches!(
                e,
                IrExpr::Local(..) | IrExpr::StackReg(..) | IrExpr::GetStatic { .. }
            )
    };
    let Some(entry) = ir.blocks.first() else {
        return false;
    };
    let mut pending = vec![entry.id];
    let mut seen = HashSet::new();
    'path: while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(b) = ir.blocks.iter().find(|b| b.id == id) else {
            return false;
        };
        pending.extend(b.exception_edges.iter().map(|e| e.handler_block));
        for stmt in &b.stmts {
            match stmt {
                IrStmt::PutStatic {
                    field,
                    value: IrExpr::IntConst(1),
                } if !already_set && is_flag(field, flag) => continue 'path,
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::Expr(value)
                | IrStmt::MonitorEnter(value)
                | IrStmt::MonitorExit(value)
                    if simple(value) => {}
                _ => return false,
            }
        }
        if !crate::fields::term_exprs(&b.terminator)
            .into_iter()
            .all(simple)
        {
            return false;
        }
        if already_set
            && let IrTerminator::CondBranch {
                cond,
                true_target,
                false_target,
            } = &b.terminator
        {
            if !implies(cond, false, flag) {
                pending.push(*true_target);
            }
            if !implies(cond, true, flag) {
                pending.push(*false_target);
            }
        } else {
            pending.extend(b.terminator.successors());
        }
    }
    true
}

/// Some applets end the process instead of keeping a stopped flag. Every normal return must
/// have gone through System.exit, including returns from a catch block.
fn exits_process(ir: &IrMethod) -> bool {
    let Some(entry) = ir.blocks.first() else {
        return false;
    };
    let mut pending = vec![entry.id];
    let mut seen = HashSet::new();
    let mut exits = false;
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(b) = ir.blocks.iter().find(|b| b.id == id) else {
            return false;
        };
        let at = b.stmts.iter().position(|s| matches!(s,
            IrStmt::Expr(IrExpr::Invoke { kind: InvokeKind::Static, method, args, .. })
            if method.owner == "java/lang/System" && method.name == "exit" && method.descriptor == "(I)V"
                && matches!(args.as_slice(), [IrExpr::IntConst(_) | IrExpr::Local(..)])
        ));
        if at != Some(0) {
            pending.extend(b.exception_edges.iter().map(|e| e.handler_block));
        }
        if at.is_some() {
            exits = true;
        } else {
            if matches!(b.terminator, IrTerminator::Return(_)) {
                return false;
            }
            pending.extend(b.terminator.successors());
        }
    }
    exits
}

/// A shared routine may also be called from the game loop on exit. It starts shutdown if it
/// exits the process or permanently sets the flag that stops both Applet.start and Applet.destroy.
fn terminal_roots(
    applet: &str,
    methods: &[Vec<IrMethod>],
    resolver: &NameResolver,
    positions: &HashMap<MethodKey, Position>,
    lifecycle: &BTreeSet<Position>,
) -> HashSet<Position> {
    let implementation = |name: &str| {
        std::iter::once(applet.to_owned())
            .chain(resolver.superclass_chain(applet))
            .find_map(|c| {
                positions
                    .get(&(c, name.to_owned(), "()V".to_owned()))
                    .copied()
            })
    };
    let Some(destroy) = implementation("destroy") else {
        return HashSet::new();
    };
    let mut roots = HashSet::from([destroy]);
    roots.extend(
        lifecycle
            .iter()
            .copied()
            .filter(|&(ci, mi)| exits_process(&methods[ci][mi])),
    );
    let Some(start) = implementation("start") else {
        return roots;
    };
    let start = &methods[start.0][start.1];
    let destroy = &methods[destroy.0][destroy.1];
    let mut flags = tested_flags(destroy);
    let start_flags = tested_flags(start);
    flags.retain(|k| {
        start_flags.contains(k)
            && guarded_before_work(start, k, true)
            && guarded_before_work(destroy, k, true)
    });
    if flags.is_empty() {
        return roots;
    }
    let mut writers = HashMap::<FieldKey, HashSet<Position>>::new();
    for (ci, class) in methods.iter().enumerate() {
        for (mi, ir) in class.iter().enumerate() {
            for stmt in ir.blocks.iter().flat_map(|b| &b.stmts) {
                if let IrStmt::PutStatic { field, value } = stmt
                    && field.descriptor == "Z"
                {
                    let key = (
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    if !flags.contains(&key) {
                        continue;
                    }
                    match value {
                        IrExpr::IntConst(1) => {
                            writers.entry(key).or_default().insert((ci, mi));
                        }
                        IrExpr::IntConst(0)
                            if ir.method_name == "<clinit>" && ir.class_name == key.0 => {}
                        _ => {
                            flags.remove(&key);
                        }
                    }
                }
            }
        }
    }
    for key in flags {
        if let Some(writes) = writers.get(&key)
            && writes.len() == 1
        {
            for &pos in writes {
                if lifecycle.contains(&pos)
                    && guarded_before_work(&methods[pos.0][pos.1], &key, false)
                {
                    roots.insert(pos);
                }
            }
        }
    }
    roots
}

/// For applet instance methods account for inherited calls, overrides and interface dispatch.
/// Keeping an extra possible caller can only keep a null check.
fn lifecycle_targets(
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    resolver: &NameResolver,
    lifecycle: &BTreeSet<Position>,
) -> HashMap<MethodKey, HashSet<Position>> {
    let families: Vec<HashSet<String>> = classes
        .iter()
        .map(|c| {
            std::iter::once(c.this_class.clone())
                .chain(resolver.all_ancestors(&c.this_class))
                .collect()
        })
        .collect();
    let mut targets = HashMap::<MethodKey, HashSet<Position>>::new();
    for &(ci, mi) in lifecycle {
        let ir = &methods[ci][mi];
        for owners in families.iter().filter(|f| f.contains(&ir.class_name)) {
            for owner in owners {
                targets
                    .entry((owner.clone(), ir.method_name.clone(), ir.descriptor.clone()))
                    .or_default()
                    .insert((ci, mi));
            }
        }
    }
    targets
}

fn exclusive_callees(
    mut terminal: HashSet<Position>,
    callers: &HashMap<Position, HashSet<Position>>,
) -> HashSet<Position> {
    loop {
        let next: Vec<_> = callers
            .iter()
            .filter(|(callee, from)| {
                !terminal.contains(callee) && !from.is_empty() && from.is_subset(&terminal)
            })
            .map(|(&callee, _)| callee)
            .collect();
        if next.is_empty() {
            return terminal;
        }
        terminal.extend(next);
    }
}

pub(super) fn shutdown_only_arrays(
    applet: &str,
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    resolver: &NameResolver,
    positions: &HashMap<MethodKey, Position>,
    lifecycle: &BTreeSet<Position>,
    constraints: &Constraints<'_>,
) -> HashSet<FieldKey> {
    let roots = terminal_roots(applet, methods, resolver, positions, lifecycle);
    let virtuals = lifecycle_targets(classes, methods, resolver, lifecycle);
    let mut callers = HashMap::<Position, HashSet<Position>>::new();
    let mut calls = Vec::new();
    for (ci, class) in methods.iter().enumerate() {
        for (mi, ir) in class.iter().enumerate() {
            crate::collect_method_direct_calls(ir, &mut calls);
            for (kind, owner, name, desc) in calls.drain(..) {
                if kind == InvokeKind::Static {
                    if let Some(k) = static_target(resolver, &owner, &name, &desc)
                        && let Some(&pos) = positions.get(&k)
                    {
                        callers.entry(pos).or_default().insert((ci, mi));
                    }
                } else if let Some(targets) = virtuals.get(&(owner, name, desc)) {
                    for &pos in targets {
                        callers.entry(pos).or_default().insert((ci, mi));
                    }
                }
            }
        }
    }
    callers.retain(|&(ci, mi), _| {
        let ir = &methods[ci][mi];
        let Some(m) = resolver.resolve_method(&ir.class_name, &ir.method_name, &ir.descriptor)
        else {
            return false;
        };
        // The browser JNI bridge dispatches instance callbacks. Its class-wide staticMethods
        // table is metadata. Explicit JNI bindings, reflection and method handles are entry points.
        !ir.method_name.starts_with('<')
            && !(ir.is_static
                && ir.method_name == "main"
                && ir.descriptor == "([Ljava/lang/String;)V")
            && !m.is_jdk_override
            && !constraints.exposed_origins.callable.contains(&m.provenance)
            && !(constraints
                .registry
                .reflection_classes
                .contains(&ir.class_name)
                && constraints
                    .registry
                    .reflection_methods
                    .contains(&ir.method_name))
            && (ir.is_static
                || !constraints
                    .registry
                    .exposes(&ir.class_name, &ir.method_name))
    });
    let terminal = exclusive_callees(roots, &callers);
    let mut teardown = HashSet::new();
    let mut live = HashSet::new();
    for (ci, class) in methods.iter().enumerate() {
        for (mi, ir) in class.iter().enumerate() {
            let clears = if terminal.contains(&(ci, mi)) {
                &mut teardown
            } else {
                &mut live
            };
            for field in ir
                .blocks
                .iter()
                .flat_map(|b| &b.stmts)
                .filter_map(cleared_field)
            {
                if field.descriptor.starts_with('[') {
                    clears.insert((
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    ));
                }
            }
        }
    }
    teardown.retain(|k| !live.contains(k));
    teardown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_applet_callbacks_stop_even_with_a_compound_guard() {
        use lazarus_classfile::load_archive;
        use lazarus_ir::{
            ClassHierarchy, deobfuscate_method, lift_method, strip_dead_write_only_fields,
        };
        use std::path::Path;

        let archive = load_archive(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../clients/rs2/647/client.jar"),
        )
        .unwrap();
        let hierarchy = ClassHierarchy::from_classes(&archive.classes);
        let classes = archive
            .classes
            .iter()
            .map(|c| c.this_class.clone())
            .collect();
        let shell = archive
            .classes
            .iter()
            .find(|c| c.this_class == "efa")
            .unwrap();
        let flag = ("ff".into(), "a".into(), "Z".into());
        let mut callbacks = Vec::new();
        for name in ["start", "destroy"] {
            let method = shell
                .methods
                .iter()
                .find(|m| m.name == name && m.descriptor == "()V")
                .unwrap();
            let mut ir = lift_method(shell, method, &classes, &hierarchy).unwrap();
            deobfuscate_method(
                &mut ir,
                &Default::default(),
                &Default::default(),
                &Default::default(),
                &hierarchy,
            );
            callbacks.push(ir);
        }
        strip_dead_write_only_fields(
            std::slice::from_ref(shell),
            std::slice::from_mut(&mut callbacks),
            &hierarchy,
        );
        for ir in &callbacks {
            assert!(tested_flags(ir).contains(&flag));
            assert!(guarded_before_work(ir, &flag, true), "{}", ir.method_name);
        }
    }

    #[test]
    fn a_shared_reset_and_its_callees_remain_live() {
        let destroy = (0, 0);
        let release = (1, 0);
        let helper = (2, 0);
        let shared = (3, 0);
        let reset = (4, 0);
        let live = (5, 0);
        let callers = HashMap::from([
            (release, HashSet::from([destroy])),
            (helper, HashSet::from([destroy, release])),
            (shared, HashSet::from([release, live])),
            (reset, HashSet::from([shared])),
        ]);
        assert_eq!(
            exclusive_callees(HashSet::from([destroy]), &callers),
            HashSet::from([destroy, release, helper]),
        );
    }
}
