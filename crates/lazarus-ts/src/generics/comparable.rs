//! Recover Comparable and Comparator operand types for declarations and erased member accesses.

use super::signatures::{class_argument, iteration_interface};
use crate::{ImportCollector, MethodEmitCtx, Result, non_null_field_type_to_ts};
use lazarus_classfile::{
    AccessFlags, BaseType, ClassFile, FieldType, MemberRef, ReturnType, parse_method_descriptor,
};
use lazarus_ir::{InvokeKind, IrExpr, IrMethod, IrTerminator, IrType, MethodKey};
use lazarus_mapping::NameResolver;
use std::collections::{BTreeSet, HashMap};

pub(crate) const COMPARABLE: &str = "java/lang/Comparable";
pub(crate) const COMPARATOR: &str = "java/util/Comparator";

pub(crate) fn erased_interface(name: &str, descriptor: &str) -> Option<&'static str> {
    match (name, descriptor) {
        ("compareTo", "(Ljava/lang/Object;)I") => Some(COMPARABLE),
        ("compare", "(Ljava/lang/Object;Ljava/lang/Object;)I") => Some(COMPARATOR),
        _ => None,
    }
}

/// Prefer the declared interface argument to evidence from an erased forwarding method.
pub(crate) fn argument(cf: &ClassFile, methods: &[IrMethod], interface: &str) -> Option<FieldType> {
    if !cf.interfaces.iter().any(|iface| iface == interface) {
        return None;
    }
    if let Some(signature) = &cf.signature {
        return class_argument(signature, interface);
    }
    // The obfuscator strips both Signature and ACC_BRIDGE and can give the delegate
    // an extra dummy parameter. A straight forwarding call still checks the exact type.
    let (_, expr) = bridge_expression(methods, interface)?;
    let operands = if interface == COMPARATOR { 2 } else { 1 };
    forwarded_argument(expr, &cf.this_class, operands)
}

/// An erased override on a subclass of a raw Comparator can recover its own operand
/// even when the abstract base accepts any Object. A conflicting inherited contract
/// precludes narrowing the override's TypeScript signature.
pub(super) fn inherit_comparator_arguments(
    classes: &[ClassFile],
    methods: &[Vec<IrMethod>],
    direct: &mut HashMap<String, FieldType>,
) {
    let by_name: HashMap<_, _> = classes
        .iter()
        .map(|cf| (cf.this_class.as_str(), cf))
        .collect();
    let mut inferred = Vec::new();
    for (cf, irs) in classes.iter().zip(methods) {
        if cf.interfaces.iter().any(|i| i == COMPARATOR) {
            continue;
        }
        let Some((_, expr)) = bridge_expression(irs, COMPARATOR) else {
            continue;
        };
        let Some(operand) = forwarded_argument(expr, &cf.this_class, 2) else {
            continue;
        };
        let mut parents: Vec<_> = cf.super_class.iter().chain(&cf.interfaces).collect();
        let mut seen = BTreeSet::new();
        let mut inherits = false;
        while let Some(parent) = parents.pop() {
            if parent == COMPARATOR {
                inherits = true;
            } else if seen.insert(parent)
                && let Some(base) = by_name.get(parent.as_str())
            {
                let incompatible = match direct.get(parent) {
                    Some(declared) => declared != &operand,
                    None => base.methods.iter().any(|m| {
                        !m.access_flags.is_abstract()
                            && erased_interface(&m.name, &m.descriptor) == Some(COMPARATOR)
                    }),
                };
                if incompatible {
                    inherits = false;
                    break;
                }
                parents.extend(base.super_class.iter().chain(&base.interfaces));
            }
        }
        if inherits {
            inferred.push((cf.this_class.clone(), operand));
        }
    }
    direct.extend(inferred);
}

fn bridge_expression<'a>(
    methods: &'a [IrMethod],
    interface: &str,
) -> Option<(&'a IrMethod, &'a IrExpr)> {
    let bridge = methods.iter().find(|m| {
        !m.is_static && erased_interface(&m.method_name, &m.descriptor) == Some(interface)
    })?;
    let [block] = bridge.blocks.as_slice() else {
        return None;
    };
    if !block.stmts.is_empty() || !block.exception_edges.is_empty() {
        return None;
    }
    let IrTerminator::Return(Some(expr)) = &block.terminator else {
        return None;
    };
    Some((bridge, expr))
}

/// The typed method an exact comparator instance's erased bridge invokes, after casting
/// operands one and two. Callers can bypass it only when the casts and extra args are redundant.
pub(super) fn sort_delegate<'a>(
    cf: &ClassFile,
    methods: &'a [IrMethod],
    async_methods: &BTreeSet<MethodKey>,
) -> Option<&'a MemberRef> {
    if cf.access_flags.is_interface()
        || cf.access_flags.is_abstract()
        || !cf.interfaces.iter().any(|iface| iface == COMPARATOR)
    {
        return None;
    }
    let (bridge, expr) = bridge_expression(methods, COMPARATOR)?;
    let IrExpr::Invoke {
        kind: InvokeKind::Virtual,
        method,
        args,
        ..
    } = expr
    else {
        return None;
    };
    if method.owner != cf.this_class
        || !matches!(
            args.as_slice(),
            [IrExpr::CheckCast { .. }, IrExpr::CheckCast { .. }, ..]
        )
    {
        return None;
    }
    forwarded_argument(expr, &cf.this_class, 2)?;
    for (name, desc) in [
        (&bridge.method_name, &bridge.descriptor),
        (&method.name, &method.descriptor),
    ] {
        let m = cf
            .methods
            .iter()
            .find(|m| &m.name == name && &m.descriptor == desc)?;
        if m.access_flags.has(
            AccessFlags::STATIC
                | AccessFlags::PRIVATE
                | AccessFlags::NATIVE
                | AccessFlags::ABSTRACT
                | AccessFlags::SUPER_OR_SYNCHRONIZED,
        ) || async_methods.contains(&(cf.this_class.clone(), name.clone(), desc.clone()))
        {
            return None;
        }
    }
    Some(method)
}

fn forwarded_argument(expr: &IrExpr, owner: &str, operands: u16) -> Option<FieldType> {
    let IrExpr::Invoke {
        kind: InvokeKind::Virtual | InvokeKind::Special | InvokeKind::Interface,
        method,
        receiver: Some(receiver),
        args,
        ..
    } = expr
    else {
        return None;
    };
    if !matches!(receiver.as_ref(), IrExpr::This(class) if class == owner) {
        return None;
    }
    let descriptor = parse_method_descriptor(&method.descriptor).ok()?;
    if descriptor.ret != ReturnType::Type(FieldType::Base(BaseType::Int))
        || descriptor.params.len() != args.len()
    {
        return None;
    }
    let mut result = None;
    let mut casts = 0;
    for (param, arg) in descriptor.params.into_iter().zip(args) {
        if let IrExpr::CheckCast {
            expr: operand,
            target,
        } = arg
        {
            if casts == operands
                || !matches!(operand.as_ref(), IrExpr::Local(lv, _) if lv.slot == casts + 1)
                || !matches!(param, FieldType::Object(_) | FieldType::Array(_))
                || IrType::from_field_type(&param) != *target
                || result.as_ref().is_some_and(|first| first != &param)
            {
                return None;
            }
            result = Some(param);
            casts += 1;
        } else if !matches!(
            arg,
            IrExpr::IntConst(_)
                | IrExpr::LongConst(_)
                | IrExpr::FloatConst(_)
                | IrExpr::DoubleConst(_)
        ) || IrType::from_field_type(&param) != arg.ty()
        {
            return None;
        }
    }
    if casts == operands { result } else { None }
}

impl MethodEmitCtx<'_> {
    /// Java permits raw interfaces at a parameterized field, argument or return. A TS
    /// assertion at that erased boundary leaves the original JVM checks in the client.
    pub(crate) fn emit_member_value(
        &mut self,
        expr: &IrExpr,
        ft: &FieldType,
        operand: Option<&FieldType>,
    ) -> Result<String> {
        let (Some(operand), FieldType::Object(interface)) = (operand, ft) else {
            return self.emit_expr_as_field_type(expr, ft);
        };
        if self.accepts_member_argument(expr, interface, operand) {
            return self.emit_expr(expr);
        }
        let v = self.emit_expr(expr)?;
        let ty = signature_value_type(
            interface,
            operand,
            self.expr_is_ts_non_null(expr),
            self.resolver,
            self.internal_classes,
            self.imports,
        );
        let src = self.actual_ts_ir_type(expr);
        if matches!(src, IrType::Ref(c) if c == *interface || c == "java/lang/Object") {
            Ok(format!("({v} as {ty})"))
        } else {
            Ok(format!("({v} as unknown as {ty})"))
        }
    }

    fn accepts_member_argument(&self, expr: &IrExpr, interface: &str, operand: &FieldType) -> bool {
        match expr {
            IrExpr::Null => true,
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                self.accepts_member_argument(then_expr, interface, operand)
                    && self.accepts_member_argument(else_expr, interface, operand)
            }
            _ => {
                let source = self
                    .known_comparison_operand(expr, interface)
                    .map(|ft| IrType::from_field_type(&ft));
                let target = IrType::from_field_type(operand);
                if iteration_interface(interface) {
                    let source = source.or_else(|| {
                        let IrType::Ref(class) = self.actual_ts_ir_type(expr) else {
                            return None;
                        };
                        if !self.is_subclass_of(&class, interface) {
                            return None;
                        }
                        self.generics
                            .expr_arg(&self.method_key(), expr, &self.generic_temps)
                            .and_then(super::Arg::ir_type)
                            .or_else(|| {
                                self.generics
                                    .iterator_interface_arg(&class, interface)
                                    .or_else(|| {
                                        self.generics.declared_interface_arg(&class, interface)
                                    })?
                                    .ir_type()
                            })
                    });
                    // Iterators produce values. ListIterator also consumes them via add/set.
                    source.is_some_and(|src| {
                        self.is_ir_assignable(&src, &target)
                            && (interface != "java/util/ListIterator" || src == target)
                    })
                } else {
                    source.is_some_and(|src| self.is_ir_assignable(&target, &src))
                }
            }
        }
    }

    /// A raw declaration can accept both erased operands directly. An inferred local can
    /// have the narrower TS type of its initializer despite its erased JVM type.
    pub(crate) fn is_raw_comparator(&self, expr: &IrExpr) -> bool {
        match expr {
            IrExpr::GetField { field, .. } | IrExpr::GetStatic { field, .. } => {
                self.internal_classes.contains(&field.owner)
                    && field.descriptor == "Ljava/util/Comparator;"
                    && self.generics.signature_field(field).is_none()
            }
            IrExpr::Invoke { method, .. } => {
                self.internal_classes.contains(&method.owner)
                    && method.descriptor.ends_with(")Ljava/util/Comparator;")
                    && self
                        .generics
                        .signature_method(method)
                        .and_then(|m| m.result.as_ref())
                        .is_none()
            }
            IrExpr::Local(lv, _) => self.readonly_params.get(lv).is_some_and(|&i| {
                matches!(&self.ir.params[i].field_type, FieldType::Object(c) if c == COMPARATOR)
                    && self
                        .generics
                        .signature_members
                        .methods
                        .get(&self.method_key())
                        .and_then(|m| m.params[i].as_ref())
                        .is_none()
            }),
            _ => false,
        }
    }

    pub(crate) fn known_comparison_operand(
        &self,
        expr: &IrExpr,
        interface: &str,
    ) -> Option<FieldType> {
        let declared = match expr {
            IrExpr::Local(lv, _) => self.readonly_params.get(lv).and_then(|&idx| {
                self.generics
                    .signature_members
                    .methods
                    .get(&self.method_key())?
                    .params[idx]
                    .as_ref()
            }),
            IrExpr::GetField { field, .. } | IrExpr::GetStatic { field, .. } => {
                self.generics.signature_field(field)
            }
            IrExpr::Invoke { method, .. } => self
                .generics
                .signature_method(method)
                .and_then(|s| s.result.as_ref()),
            _ => None,
        };
        let actual = self.actual_ts_ir_type(expr);
        declared
            .filter(|_| matches!(&actual, IrType::Ref(c) if c == interface))
            .cloned()
            .or_else(|| {
                let IrType::Ref(c) = actual else { return None };
                if let Some(arg) = self.generics.comparison_arg(&c, interface) {
                    return Some(arg.clone());
                }
                if interface == COMPARABLE
                    && c != COMPARABLE
                    && !self.internal_classes.contains(&c)
                    && self.is_subclass_of(&c, COMPARABLE)
                {
                    return Some(FieldType::Object(c));
                }
                None
            })
    }
}

/// Java strings implement Comparable but are primitive strings in the emitted client.
/// Only value positions that can hold a string need the runtime's broader type.
pub(crate) fn comparison_type(
    interface: &str,
    arg: Option<&FieldType>,
    allow_java_string: bool,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    imports.use_jdk_type(interface);
    let name = imports.jdk_symbol(interface);
    let ty = arg.map_or_else(
        || "unknown".to_string(),
        |ft| non_null_field_type_to_ts(ft, resolver, internal_classes, imports),
    );
    if allow_java_string && interface == COMPARABLE && matches!(ty.as_str(), "unknown" | "string") {
        format!("{name}.Value<{ty}>")
    } else {
        format!("{name}<{ty}>")
    }
}

pub(crate) fn signature_value_type(
    interface: &str,
    arg: &FieldType,
    non_null: bool,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    let ty = comparison_type(
        interface,
        Some(arg),
        true,
        resolver,
        internal_classes,
        imports,
    );
    if non_null { ty } else { format!("{ty} | null") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generics::signatures::{declared_argument, method_arguments};
    use lazarus_classfile::{MemberRef, parse_field_descriptor};
    use lazarus_ir::{LocalVar, TypeBucket};

    #[test]
    fn reads_only_top_level_interfaces_and_concrete_arguments() {
        let class = "<T::Ljava/lang/Comparable<LBound;>;>LHolder<Ljava/lang/Comparable<LNested;>;>;Ljava/lang/Comparable<[I>;";
        assert_eq!(
            class_argument(class, COMPARABLE),
            parse_field_descriptor("[I").ok()
        );
        let raw = "<T::Ljava/lang/Comparable<LBound;>;>LHolder<Ljava/lang/Comparable<LNested;>;>;Ljava/lang/Comparable;";
        assert_eq!(class_argument(raw, COMPARABLE), None);
        let both = "Ljava/lang/Object;Ljava/util/Comparator<LA;>;Ljava/lang/Comparable<LB;>;";
        assert_eq!(
            class_argument(both, COMPARATOR),
            parse_field_descriptor("LA;").ok()
        );
        assert_eq!(
            class_argument(both, COMPARABLE),
            parse_field_descriptor("LB;").ok()
        );
        assert_eq!(
            declared_argument("Ljava/lang/Comparable<Ljava/lang/String;>;"),
            Some(FieldType::Object("java/lang/String".into()))
        );
        assert_eq!(
            declared_argument("Ljava/lang/Comparable<[LPkg.Inner;>;"),
            parse_field_descriptor("[LPkg$Inner;").ok()
        );
        for arg in [
            "*",
            "+LBound;",
            "-LBound;",
            "TT;",
            "[TT;",
            "I",
            "LList<LX;>;",
            "LA;LB;",
        ] {
            assert_eq!(
                declared_argument(&format!("Ljava/lang/Comparable<{arg}>;")),
                None
            );
        }
    }

    #[test]
    fn bridge_requires_a_cast_of_the_argument_to_the_delegate_parameter() {
        let cast = |slot| IrExpr::CheckCast {
            expr: Box::new(IrExpr::Local(
                LocalVar {
                    slot,
                    bucket: TypeBucket::Ref,
                },
                IrType::Ref("java/lang/Object".into()),
            )),
            target: IrType::Ref("Element".into()),
        };
        let delegate = |descriptor: &str, args| IrExpr::Invoke {
            kind: InvokeKind::Virtual,
            method: MemberRef {
                owner: "Entry".into(),
                name: "a".into(),
                descriptor: descriptor.into(),
                is_interface: false,
            },
            receiver: Some(Box::new(IrExpr::This("Entry".into()))),
            args,
            ret_ty: IrType::Int,
        };
        let call = delegate("(BLElement;)I", vec![IrExpr::IntConst(7), cast(1)]);
        assert_eq!(
            forwarded_argument(&call, "Entry", 1),
            Some(FieldType::Object("Element".into()))
        );
        assert_eq!(forwarded_argument(&call, "Other", 1), None);
        let call = delegate("(LElement;)I", vec![cast(2)]);
        assert_eq!(forwarded_argument(&call, "Entry", 1), None);
        let call = delegate("(Ljava/lang/Object;)I", vec![cast(1)]);
        assert_eq!(forwarded_argument(&call, "Entry", 1), None);
        let call = delegate("(LElement;LElement;)I", vec![cast(1), cast(1)]);
        assert_eq!(forwarded_argument(&call, "Entry", 1), None);
        assert_eq!(forwarded_argument(&call, "Entry", 2), None);
        let call = delegate(
            "(LElement;LElement;I)I",
            vec![cast(1), cast(2), IrExpr::IntConst(17)],
        );
        assert_eq!(
            forwarded_argument(&call, "Entry", 2),
            parse_field_descriptor("LElement;").ok()
        );
        let call = delegate("(LElement;LElement;)I", vec![cast(2), cast(1)]);
        assert_eq!(forwarded_argument(&call, "Entry", 2), None);
    }

    #[test]
    fn sort_keeps_a_synchronized_or_async_comparator_bridge() {
        use crate::clinit_tests::{class_for, method};
        let target = MemberRef {
            owner: "Ordering".into(),
            name: "byKey".into(),
            descriptor: "(LElement;LElement;)I".into(),
            is_interface: false,
        };
        let operand = |slot| IrExpr::CheckCast {
            expr: Box::new(IrExpr::Local(
                LocalVar {
                    slot,
                    bucket: TypeBucket::Ref,
                },
                IrType::Ref("java/lang/Object".into()),
            )),
            target: IrType::Ref("Element".into()),
        };
        let bridge = method(
            "Ordering",
            "compare",
            "(Ljava/lang/Object;Ljava/lang/Object;)I",
            vec![],
            Some(IrExpr::Invoke {
                kind: InvokeKind::Virtual,
                method: target.clone(),
                receiver: Some(Box::new(IrExpr::This("Ordering".into()))),
                args: vec![operand(1), operand(2)],
                ret_ty: IrType::Int,
            }),
        );
        let delegate = method(
            "Ordering",
            "byKey",
            &target.descriptor,
            vec![],
            Some(IrExpr::IntConst(0)),
        );
        let mut class = class_for(&bridge, &[COMPARATOR]);
        class.methods.extend(class_for(&delegate, &[]).methods);
        let methods = [bridge, delegate];
        assert_eq!(
            sort_delegate(&class, &methods, &BTreeSet::new()),
            Some(&target)
        );
        for i in 0..2 {
            let m = &methods[i];
            let suspended = [(
                m.class_name.clone(),
                m.method_name.clone(),
                m.descriptor.clone(),
            )]
            .into();
            assert_eq!(sort_delegate(&class, &methods, &suspended), None);
            class.methods[i].access_flags =
                AccessFlags(AccessFlags::PUBLIC | AccessFlags::SUPER_OR_SYNCHRONIZED);
            assert_eq!(sort_delegate(&class, &methods, &BTreeSet::new()), None);
            class.methods[i].access_flags = AccessFlags(AccessFlags::PUBLIC);
        }
    }

    #[test]
    fn reads_method_parameters_and_result_by_descriptor_index() {
        let signature = "<T::Ljava/lang/Comparable<TT;>;>(JLjava/util/List<LMap<TT;>;>;[Ljava/lang/Comparable<LA;>;Ljava/lang/Comparable<[I>;)Ljava/lang/Comparable<LB;>;^TT;";
        let (params, result) = method_arguments(signature).unwrap();
        assert_eq!(
            params,
            [None, None, None, parse_field_descriptor("[I").ok()]
        );
        assert_eq!(result, Some(FieldType::Object("B".into())));
        assert_eq!(
            method_arguments("(Ljava/lang/Comparable;)V"),
            Some((vec![None], None))
        );
        assert_eq!(method_arguments("(Ljava/lang/Comparable<LB;>)V"), None);
    }
}
