//! Infer the two erased fields of a pair independently for each set of aliases.

use super::{Arg, Generics, OBJECT, analyse};
use lazarus_classfile::ClassFile;
use lazarus_ir::{IrExpr, IrMethod, IrStmt, IrTerminator};
use std::collections::{BTreeSet, HashMap, HashSet};

const OBJECT_DESC: &str = "Ljava/lang/Object;";
const CTOR: &str = "(Ljava/lang/Object;Ljava/lang/Object;)V";

pub fn pair_param_ts(slot: usize, non_null: bool) -> String {
    let name = ["First", "Second"][slot];
    if non_null {
        name.into()
    } else {
        format!("{name} | null")
    }
}

impl Generics {
    pub fn pair_component(&self, owner: &str, name: &str, desc: &str) -> Option<usize> {
        if desc != OBJECT_DESC {
            return None;
        }
        self.pairs.get(owner)?.iter().position(|f| f == name)
    }
}

fn components(c: &ClassFile, methods: &[IrMethod]) -> Option<[String; 2]> {
    let fields: Vec<_> = c
        .fields
        .iter()
        .filter(|f| !f.access_flags.is_static())
        .collect();
    if fields.len() != 2
        || fields.iter().any(|f| f.descriptor != OBJECT_DESC)
        || c.methods
            .iter()
            .any(|m| m.access_flags.is_native() || m.name == "<init>" && m.descriptor != CTOR)
    {
        return None;
    }
    let ctor = methods
        .iter()
        .find(|m| m.method_name == "<init>" && m.descriptor == CTOR)?;
    let [body] = ctor.blocks.as_slice() else {
        return None;
    };
    if !matches!(body.terminator, IrTerminator::Return(None)) || !body.exception_edges.is_empty() {
        return None;
    }
    let mut names = [None, None];
    for s in &body.stmts {
        match s {
            IrStmt::PutField {
                field,
                receiver: IrExpr::This(_),
                value: IrExpr::Local(p, _),
            } if field.owner == c.this_class
                && fields
                    .iter()
                    .any(|f| f.name == field.name && f.descriptor == field.descriptor) =>
            {
                let i = ctor
                    .params
                    .iter()
                    .position(|v| v.slot == p.slot && v.ir_type.bucket() == p.bucket)?;
                if names[i].replace(field.name.clone()).is_some() {
                    return None;
                }
            }
            IrStmt::Expr(IrExpr::Invoke {
                method,
                receiver: Some(r),
                args,
                ..
            }) if method.owner == OBJECT
                && method.name == "<init>"
                && args.is_empty()
                && matches!(r.as_ref(), IrExpr::This(_)) => {}
            _ => return None,
        }
    }
    let [Some(a), Some(b)] = names else {
        return None;
    };
    if a == b {
        return None;
    }
    // Methods may inspect the components (equals/hashCode are common). A method that
    // passes its own pair elsewhere or mutates it needs a receiver-sensitive call analysis.
    for m in methods.iter().filter(|m| m.method_name != "<init>") {
        for b in &m.blocks {
            if b.stmts.iter().any(|s| {
                matches!(s, IrStmt::PutField { field, .. }
                if field.owner == c.this_class && field.descriptor == OBJECT_DESC)
            }) {
                return None;
            }
            for root in b
                .stmts
                .iter()
                .flat_map(crate::fields::stmt_exprs)
                .chain(crate::fields::term_exprs(&b.terminator))
            {
                if !component_reads_only(root) {
                    return None;
                }
            }
        }
    }
    Some([a, b])
}

fn component_reads_only(e: &IrExpr) -> bool {
    match e {
        IrExpr::This(_) => false,
        IrExpr::GetField { receiver, .. } if matches!(receiver.as_ref(), IrExpr::This(_)) => true,
        _ => crate::fields::children(e)
            .into_iter()
            .all(component_reads_only),
    }
}

fn find_shapes(
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    opaque: &BTreeSet<String>,
) -> HashMap<String, [String; 2]> {
    let parents: HashSet<_> = classes
        .iter()
        .filter_map(|c| c.super_class.as_deref())
        .collect();
    classes
        .iter()
        .zip(methods)
        .filter(|(c, _)| {
            c.super_class.as_deref() == Some(OBJECT)
                && !parents.contains(c.this_class.as_str())
                && !c.access_flags.is_interface()
                && !c.access_flags.is_abstract()
                && c.interfaces.is_empty()
                && !opaque.contains(&c.this_class)
        })
        .filter_map(|(c, ms)| Some((c.this_class.clone(), components(c, ms)?)))
        .collect()
}

pub(super) fn infer(
    g: &mut Generics,
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    internal: &BTreeSet<String>,
    opaque: &BTreeSet<String>,
) {
    g.pairs = find_shapes(classes, methods, opaque);
    g.pairs.retain(|c, _| !g.bound.contains_key(c));
    if g.pairs.is_empty() {
        return;
    }
    let containers = g
        .pairs
        .keys()
        .map(|c| (c.clone(), OBJECT.to_string()))
        .collect();
    let mut args = HashMap::new();
    for slot in 0..2 {
        // Use the same whole-program alias and escape rules as for single-element containers.
        let r = analyse(
            g,
            &containers,
            &HashSet::new(),
            classes,
            methods,
            internal,
            super::Analysis::Pair(slot),
            &HashMap::new(),
        );
        for (loc, arg) in r.args {
            if let Arg::Pair { class, mut parts } = arg {
                let (_, slots) = args.entry(loc).or_insert_with(|| (class, [None, None]));
                slots[slot] = parts[slot].take();
            }
        }
    }
    g.args.extend(
        args.into_iter()
            .map(|(l, (class, parts))| (l, Arg::Pair { class, parts })),
    );
}
