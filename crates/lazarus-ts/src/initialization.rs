use std::collections::{BTreeSet, HashMap, HashSet};

use lazarus_classfile::{ClassFile, MemberRef};
use lazarus_ir::{
    ClassHierarchy, IrExpr, IrMethod, IrStmt, IrTerminator, MethodKey, StaticFieldKey,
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
    let mut owners = HashSet::new();
    for (class, methods) in classes.iter().zip(methods) {
        let owner = &class.this_class;
        let ordered_body = methods
            .iter()
            .find(|m| m.method_name == "<clinit>")
            .is_some_and(|m| !independent_initializer(m));
        let ordered_declaration = class.fields.iter().any(|f| {
            f.access_flags.is_static()
                && hoisted
                    .get(&(owner.clone(), f.name.clone(), f.descriptor.clone()))
                    .is_some_and(|v| !independent_value(v))
        });
        if ordered_body || ordered_declaration {
            owners.insert(owner.clone());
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

/// Index accesses to statics that can change after their declaring class initializes.
/// An initializer that reads or writes one on another class must observe first-use order.
pub(crate) fn mutable_static_accesses(
    methods: &[Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) -> HashMap<MethodKey, HashSet<String>> {
    let mut writes = HashSet::new();
    for m in methods.iter().flatten() {
        visit_static_accesses(m, |field, write| {
            if write {
                let owner = hierarchy
                    .declaring_field_owner(field)
                    .unwrap_or(&field.owner);
                if m.method_name != "<clinit>" || owner != m.class_name {
                    writes.insert((
                        owner.to_owned(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    ));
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
