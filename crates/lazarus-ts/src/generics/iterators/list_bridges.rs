//! Recover an erased ArrayList specialization from the subclass's checked JVM bridges.

use super::Arg;
use lazarus_classfile::{AccessFlags, ClassFile};
use lazarus_ir::{IrExpr, IrMethod, IrStmt, IrTerminator, IrType};

pub(super) const ARRAY_LIST: &str = "java/util/ArrayList";
pub(super) const SET: &str = "(ILjava/lang/Object;)Ljava/lang/Object;";

/// Each erased mutator must cast its element input and forward the call to the corresponding
/// typed overload. The get/set results must agree with that argument. Inherited bulk operations
/// can still accept raw collections, so this is a declaration fact and never a checkcast proof.
pub(super) fn argument(cf: &ClassFile, methods: &[IrMethod]) -> Option<Arg> {
    if cf.super_class.as_deref() != Some(ARRAY_LIST) {
        return None;
    }
    let mut element = None;
    for (name, descriptor) in [
        ("add", "(Ljava/lang/Object;)Z"),
        ("add", "(ILjava/lang/Object;)V"),
        ("set", SET),
    ] {
        cf.methods.iter().find(|m| {
            m.name == name
                && m.descriptor == descriptor
                && m.access_flags.has(AccessFlags::VOLATILE_OR_BRIDGE)
        })?;
        let ir = methods
            .iter()
            .find(|m| !m.is_static && m.method_name == name && m.descriptor == descriptor)?;
        let [block] = ir.blocks.as_slice() else {
            return None;
        };
        let call = match (block.stmts.as_slice(), &block.terminator) {
            ([], IrTerminator::Return(Some(call))) => call,
            ([IrStmt::Expr(call)], IrTerminator::Return(None)) => call,
            _ => return None,
        };
        let IrExpr::Invoke {
            method,
            receiver: Some(r),
            args,
            ..
        } = call
        else {
            return None;
        };
        if method.name != name
            || method.owner != cf.this_class
            || !matches!(r.as_ref(), IrExpr::This(_))
        {
            return None;
        }
        let IrExpr::CheckCast {
            expr,
            target: IrType::Ref(item),
        } = args.last()?
        else {
            return None;
        };
        if !matches!(expr.as_ref(), IrExpr::Local(slot, _) if slot.slot == ir.params.last()?.slot)
            || element.replace(item).is_some_and(|old| old != item)
            || method.descriptor != descriptor.replace("Ljava/lang/Object;", &format!("L{item};"))
        {
            return None;
        }
    }
    let item = element?;
    let get = format!("(I)L{item};");
    cf.methods
        .iter()
        .any(|m| !m.access_flags.is_static() && m.name == "get" && m.descriptor == get)
        .then(|| Arg::Class(item.clone()))
}
