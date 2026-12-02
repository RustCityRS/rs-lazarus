//! Keep the short path of a large static method inlineable when its caller passes literal null.
//! The 647 map passes null location arrays for empty tiles hundreds of thousands of times.

use std::collections::{BTreeMap, BTreeSet};

use lazarus_cfg::{StructuredStmt, structure_method};
use lazarus_classfile::{AccessFlags, ClassFile, ReturnType};
use lazarus_ir::{
    InvokeKind, IrCondition, IrExpr, IrMethod, IrStmt, LocalVar, MethodKey, find_readonly_params,
};

// Small methods already inline. Bound the amount of code duplicated for larger ones.
const MIN_METHOD_BYTES: usize = 128;
const MAX_PREFIX_STATEMENTS: usize = 24;

pub(super) struct NullPrefix {
    pub param: usize,
    pub body: Vec<StructuredStmt>,
}

/// A same-class invokestatic can call a private specialization using the original argument list.
/// Even an argument unused by the prefix may access an array, call a method, or throw.
pub(super) fn find_null_prefixes(
    cf: &ClassFile,
    methods: &[IrMethod],
    async_methods: &BTreeSet<MethodKey>,
) -> BTreeMap<MethodKey, NullPrefix> {
    let mut calls: BTreeMap<_, BTreeSet<usize>> = BTreeMap::new();
    for block in methods.iter().flat_map(|m| &m.blocks) {
        for stmt in &block.stmts {
            let IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Static,
                method,
                args,
                ..
            }) = stmt
            else {
                continue;
            };
            if method.owner == cf.this_class {
                for (i, arg) in args.iter().enumerate() {
                    if matches!(arg, IrExpr::Null) {
                        calls
                            .entry((&method.name, &method.descriptor))
                            .or_default()
                            .insert(i);
                    }
                }
            }
        }
    }
    let mut prefixes = BTreeMap::new();
    for (method, ir) in cf.methods.iter().zip(methods) {
        let Some(args) = calls.get(&(&method.name, &method.descriptor)) else {
            continue;
        };
        let key = (
            cf.this_class.clone(),
            method.name.clone(),
            method.descriptor.clone(),
        );
        if !method.access_flags.is_static()
            || method.access_flags.has(AccessFlags::SUPER_OR_SYNCHRONIZED)
            || ir.return_type != ReturnType::Void
            || async_methods.contains(&key)
            || method
                .code
                .as_ref()
                .is_none_or(|c| c.raw_code.len() < MIN_METHOD_BYTES)
        {
            continue;
        }
        if let Some(prefix) = null_prefix(structure_method(ir), &find_readonly_params(ir), args) {
            prefixes.insert(key, prefix);
        }
    }
    prefixes
}

fn null_prefix(
    mut body: Vec<StructuredStmt>,
    readonly: &BTreeMap<LocalVar, usize>,
    null_args: &BTreeSet<usize>,
) -> Option<NullPrefix> {
    for (i, stmt) in body.iter().enumerate() {
        let StructuredStmt::If {
            cond:
                IrCondition::IsNull {
                    is_null: true,
                    expr: IrExpr::Local(local, _),
                },
            then_body,
            else_body,
        } = stmt
        else {
            continue;
        };
        if matches!(then_body.as_slice(), [StructuredStmt::Return(None)])
            && else_body.is_empty()
            && let Some(&param) = readonly.get(local)
            && null_args.contains(&param)
            && short_prefix(&body[..i]).is_some_and(|size| size <= MAX_PREFIX_STATEMENTS)
        {
            body.truncate(i);
            return Some(NullPrefix { param, body });
        }
    }
    None
}

/// Duplicate only a small, loop-free prefix. The caller's engine can inline the result.
fn short_prefix(stmts: &[StructuredStmt]) -> Option<usize> {
    let mut size = 0;
    for stmt in stmts {
        size += match stmt {
            StructuredStmt::Ir(_) | StructuredStmt::Return(_) | StructuredStmt::Throw(_) => 1,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => 1 + short_prefix(then_body)? + short_prefix(else_body)?,
            _ => return None,
        };
    }
    Some(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_ir::{IrType, TypeBucket};

    #[test]
    fn preserves_effects_before_a_return_on_an_unchanged_null_argument() {
        let local = LocalVar {
            slot: 3,
            bucket: TypeBucket::Ref,
        };
        let effect = StructuredStmt::Ir(IrStmt::Expr(IrExpr::ArrayLength(Box::new(IrExpr::Null))));
        let guard = StructuredStmt::If {
            cond: IrCondition::IsNull {
                is_null: true,
                expr: IrExpr::Local(local, IrType::Ref("Object".into())),
            },
            then_body: vec![StructuredStmt::Return(None)],
            else_body: vec![],
        };
        let body = vec![effect.clone(), guard, StructuredStmt::Throw(IrExpr::Null)];
        let args = BTreeSet::from([2]);
        let readonly = BTreeMap::from([(local, 2)]);
        // A reassigned parameter, or a literal null in a different position, proves nothing.
        assert!(null_prefix(body.clone(), &BTreeMap::new(), &args).is_none());
        assert!(null_prefix(body.clone(), &readonly, &BTreeSet::from([3])).is_none());
        let prefix = null_prefix(body, &readonly, &args).unwrap();
        assert_eq!(prefix.param, 2);
        assert_eq!(prefix.body, vec![effect]);
    }
}
