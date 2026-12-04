//! Can a fresh helper receive its constructing owner without exposing the owner's default field?

use std::collections::{HashMap, HashSet};

use lazarus_classfile::{AccessFlags, ClassFile};
use lazarus_ir::{InvokeKind, IrExpr, IrMethod, IrStmt, IrTerminator};

use super::{FieldKey, children, term_exprs};

type Signature<'a> = (&'a str, &'a str);
type Method<'a> = (&'a str, Signature<'a>);

pub(super) struct FreshConstructors<'a> {
    supers: HashMap<&'a str, &'a str>,
    methods: HashMap<&'a str, HashMap<Signature<'a>, &'a IrMethod>>,
}

impl<'a> FreshConstructors<'a> {
    pub(super) fn new(classes: &'a [ClassFile], methods: &'a [Vec<IrMethod>]) -> Self {
        let mut eligible = HashMap::new();
        for (cf, irs) in classes.iter().zip(methods) {
            // An opaque superclass or finalizer could expose the helper itself, including
            // when its constructor fails after storing a reference to the owner.
            if cf
                .methods
                .iter()
                .any(|m| m.name == "finalize" && m.descriptor == "()V")
            {
                continue;
            }
            let concrete: HashSet<_> = cf
                .methods
                .iter()
                .filter(|m| {
                    !m.access_flags.has(
                        AccessFlags::NATIVE
                            | AccessFlags::STATIC
                            | AccessFlags::ABSTRACT
                            | AccessFlags::SUPER_OR_SYNCHRONIZED,
                    )
                })
                .map(|m| (m.name.as_str(), m.descriptor.as_str()))
                .collect();
            let bodies = irs
                .iter()
                .filter_map(|ir| {
                    let key = (ir.method_name.as_str(), ir.descriptor.as_str());
                    (concrete.contains(&key) && !ir.blocks.is_empty()).then_some((key, ir))
                })
                .collect();
            eligible.insert(cf.this_class.as_str(), bodies);
        }
        Self {
            supers: classes
                .iter()
                .filter_map(|c| Some((c.this_class.as_str(), c.super_class.as_deref()?)))
                .collect(),
            methods: eligible,
        }
    }

    pub(super) fn can_capture(&self, class: &str, desc: &str, target: &FieldKey) -> bool {
        self.can_run(class, desc, target, true)
    }

    pub(super) fn can_run_super(&self, class: &str, desc: &str, target: &FieldKey) -> bool {
        self.can_run(class, desc, target, false)
    }

    fn can_run(&self, class: &str, desc: &str, target: &FieldKey, exact_receiver: bool) -> bool {
        let mut ancestor = class;
        let mut lineage = HashSet::new();
        while ancestor != "java/lang/Object" {
            if !lineage.insert(ancestor) || !self.methods.contains_key(ancestor) {
                return false;
            }
            let Some(parent) = self.supers.get(ancestor) else {
                return false;
            };
            ancestor = parent;
        }
        let mut pending = vec![(class, ("<init>", desc))];
        let mut visited = HashSet::new();
        while let Some((owner, key)) = pending.pop() {
            if !visited.insert((owner, key)) {
                continue;
            }
            let Some(ir) = self
                .methods
                .get(owner)
                .and_then(|methods| methods.get(&key))
            else {
                return false;
            };
            let check = |expr: &'a IrExpr, calls: &mut Vec<_>| {
                can_evaluate(
                    expr,
                    owner,
                    target,
                    &self.supers,
                    exact_receiver && owner == class,
                    calls,
                )
            };
            for block in &ir.blocks {
                if matches!(block.terminator, IrTerminator::Throw(_)) {
                    return false;
                }
                for stmt in &block.stmts {
                    let Some(value) = confined_value(stmt) else {
                        return false;
                    };
                    if !check(value, &mut pending) {
                        return false;
                    }
                }
                for expr in term_exprs(&block.terminator) {
                    if !check(expr, &mut pending) {
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// A reference to the owner, or to the fresh helper containing it, can only be stored
/// in a local or on the helper itself. An exception or callback must not carry it out.
fn confined_value(stmt: &IrStmt) -> Option<&IrExpr> {
    match stmt {
        IrStmt::PutField {
            receiver: IrExpr::This(_),
            value,
            ..
        }
        | IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::Expr(value) => Some(value),
        _ => None,
    }
}

fn can_evaluate<'a>(
    expr: &'a IrExpr,
    class: &str,
    target: &FieldKey,
    supers: &HashMap<&str, &str>,
    exact_receiver: bool,
    pending: &mut Vec<Method<'a>>,
) -> bool {
    match expr {
        IrExpr::GetField { field, .. } => {
            // Bytecode can name a subclass of the declaring class for an inherited field.
            if !exact_receiver
                || !supers.contains_key(field.owner.as_str())
                || (field.name == target.1 && field.descriptor == target.2)
            {
                return false;
            }
        }
        IrExpr::Invoke {
            kind,
            method,
            receiver: Some(r),
            args,
            ..
        } if matches!(r.as_ref(), IrExpr::This(_))
            && (*kind == InvokeKind::Special
                || (*kind == InvokeKind::Virtual && exact_receiver)) =>
        {
            let super_init = *kind == InvokeKind::Special
                && method.name == "<init>"
                && supers.get(class).copied() == Some(method.owner.as_str());
            if method.owner == class || (super_init && method.owner != "java/lang/Object") {
                pending.push((&method.owner, (&method.name, &method.descriptor)));
            } else if !(super_init && method.descriptor == "()V") {
                return false;
            }
            return args
                .iter()
                .all(|a| can_evaluate(a, class, target, supers, exact_receiver, pending));
        }
        // A superclass could manufacture an alias used after super() returns. Keep it
        // from storing or returning its receiver, directly or through its locals.
        IrExpr::This(_) => return exact_receiver,
        IrExpr::ArrayLoad { .. } if !exact_receiver => return false,
        // With its receiver still private, a superclass can allocate another object
        // without sharing the receiver or any of its fields with the new constructor.
        IrExpr::NewObject { args, .. } | IrExpr::NewExternal { args, .. }
            if !exact_receiver && args.is_empty() =>
        {
            return true;
        }
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::Local(..)
        | IrExpr::Temp(..)
        | IrExpr::StackReg(..)
        | IrExpr::PostIncLocal { .. }
        | IrExpr::BinOp { .. }
        | IrExpr::UnOp { .. }
        | IrExpr::ArrayLoad { .. }
        | IrExpr::ArrayLength(_)
        | IrExpr::NewArray { .. }
        | IrExpr::ArrayInit { .. }
        | IrExpr::MultiANewArray { .. }
        | IrExpr::Ternary { .. } => {}
        // Includes static first-use, arbitrary calls, reference string conversion, and
        // increments on foreign objects. Their effects are outside this proof.
        _ => return false,
    }
    children(expr)
        .into_iter()
        .all(|child| can_evaluate(child, class, target, supers, exact_receiver, pending))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::{MemberRef, ReturnType};
    use lazarus_ir::{IrBlock, IrType};

    fn member(owner: &str, name: &str, desc: &str) -> MemberRef {
        MemberRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
            is_interface: false,
        }
    }

    fn method(name: &str, stmt: IrStmt) -> IrMethod {
        IrMethod {
            class_name: "Helper".into(),
            method_name: name.into(),
            descriptor: "()V".into(),
            is_static: false,
            params: vec![],
            return_type: ReturnType::Void,
            blocks: vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts: vec![stmt],
                terminator: IrTerminator::Return(None),
                exception_edges: vec![],
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: Default::default(),
            stack_regs: Default::default(),
            slot_names: Default::default(),
            slot_origins: Default::default(),
        }
    }

    fn checked(body: IrStmt, virtual_call: bool) -> (bool, bool) {
        let ctor = method(
            "<init>",
            IrStmt::Expr(IrExpr::Invoke {
                kind: if virtual_call {
                    InvokeKind::Virtual
                } else {
                    InvokeKind::Special
                },
                method: member("Helper", "reset", "()V"),
                receiver: Some(Box::new(IrExpr::This("Helper".into()))),
                args: vec![],
                ret_ty: IrType::Void,
            }),
        );
        let reset = method("reset", body);
        let index = FreshConstructors {
            supers: [
                ("Helper", "java/lang/Object"),
                ("Owner", "java/lang/Object"),
                ("SubOwner", "Owner"),
            ]
            .into(),
            methods: [(
                "Helper",
                [(("<init>", "()V"), &ctor), (("reset", "()V"), &reset)].into(),
            )]
            .into(),
        };
        let field = ("Owner".into(), "iterator".into(), "LHelper;".into());
        (
            index.can_capture("Helper", "()V", &field),
            index.can_run_super("Helper", "()V", &field),
        )
    }

    #[test]
    fn fresh_helper_checks_the_body_of_its_virtual_calls() {
        let owner = IrExpr::GetField {
            receiver: Box::new(IrExpr::This("Helper".into())),
            field: member("Helper", "owner", "LOwner;"),
            ty: IrType::Ref("Owner".into()),
        };
        let read = |field| {
            IrStmt::Expr(IrExpr::GetField {
                field,
                receiver: Box::new(owner.clone()),
                ty: IrType::Ref("Helper".into()),
            })
        };
        assert_eq!(
            checked(read(member("Owner", "buckets", "[I")), true),
            (true, false)
        );
        assert!(!checked(read(member("SubOwner", "iterator", "LHelper;")), true).0);
        assert!(
            !checked(
                IrStmt::PutStatic {
                    field: member("Helper", "published", "LOwner;"),
                    value: owner
                },
                true
            )
            .0
        );
    }

    #[test]
    fn superclass_only_calls_cannot_leave_an_alias_to_the_receiver() {
        let put = |value| IrStmt::PutField {
            receiver: IrExpr::This("Helper".into()),
            field: member("Helper", "alias", "LHelper;"),
            value,
        };
        assert_eq!(checked(put(IrExpr::Null), false), (true, true));
        assert_eq!(
            checked(put(IrExpr::This("Helper".into())), false),
            (true, false)
        );
    }

    #[test]
    fn superclass_chain_requires_each_constructor_to_be_confined() {
        let child = method(
            "<init>",
            IrStmt::Expr(IrExpr::Invoke {
                kind: InvokeKind::Special,
                method: member("Base", "<init>", "()V"),
                receiver: Some(Box::new(IrExpr::This("Helper".into()))),
                args: vec![],
                ret_ty: IrType::Void,
            }),
        );
        let check = |value| {
            let base = method(
                "<init>",
                IrStmt::PutField {
                    field: member("Base", "state", "LState;"),
                    receiver: IrExpr::This("Base".into()),
                    value,
                },
            );
            let index = FreshConstructors {
                supers: [("Helper", "Base"), ("Base", "java/lang/Object")].into(),
                methods: [
                    ("Helper", [(("<init>", "()V"), &child)].into()),
                    ("Base", [(("<init>", "()V"), &base)].into()),
                ]
                .into(),
            };
            index.can_run_super(
                "Helper",
                "()V",
                &("Owner".into(), "iterator".into(), "LHelper;".into()),
            )
        };
        assert!(check(IrExpr::NewObject {
            class: "State".into(),
            ctor_desc: "()V".into(),
            args: vec![]
        }));
        assert!(!check(IrExpr::This("Base".into())));
    }
}
