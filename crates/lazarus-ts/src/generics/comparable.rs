//! Recover Java Comparable operand types for declarations and erased member accesses.

use crate::{ImportCollector, MethodEmitCtx, Result, non_null_field_type_to_ts};
use lazarus_classfile::{
    BaseType, ClassFile, FieldType, ReturnType, parse_field_descriptor, parse_method_descriptor,
};
use lazarus_ir::{InvokeKind, IrExpr, IrMethod, IrTerminator, IrType, MethodKey};
use lazarus_mapping::NameResolver;
use std::collections::{BTreeSet, HashMap};

pub(crate) const COMPARABLE: &str = "java/lang/Comparable";

/// Declared operand types are also needed at erased writes, calls and returns.
/// Java permits unchecked conversions from raw Comparable at those boundaries.
#[derive(Default)]
pub(crate) struct Members {
    pub fields: HashMap<MethodKey, FieldType>,
    pub methods: HashMap<MethodKey, MethodArguments>,
}

pub(crate) struct MethodArguments {
    pub params: Vec<Option<FieldType>>,
    pub result: Option<FieldType>,
}

impl Members {
    pub fn collect(classes: &[ClassFile], lifted: &[Vec<IrMethod>]) -> Self {
        let mut members = Self::default();
        for (cf, methods) in classes.iter().zip(lifted) {
            for f in &cf.fields {
                if let Some(arg) = f.signature.as_deref().and_then(declared_argument) {
                    members.fields.insert(
                        (cf.this_class.clone(), f.name.clone(), f.descriptor.clone()),
                        arg,
                    );
                }
            }
            for (m, ir) in cf.methods.iter().zip(methods) {
                if let Some((params, result)) = m
                    .signature
                    .as_deref()
                    .filter(|s| s.contains("Ljava/lang/Comparable<"))
                    .and_then(method_arguments)
                    && params.len() == ir.params.len()
                    && (result.is_some() || params.iter().any(Option::is_some))
                {
                    members.methods.insert(
                        (cf.this_class.clone(), m.name.clone(), m.descriptor.clone()),
                        MethodArguments { params, result },
                    );
                }
            }
        }
        members
    }
}

pub(crate) fn is_erased_compare(name: &str, descriptor: &str) -> bool {
    name == "compareTo" && descriptor == "(Ljava/lang/Object;)I"
}

/// A concrete Comparable argument from a single JVM field type signature.
pub(crate) fn declared_argument(signature: &str) -> Option<FieldType> {
    let arg = signature
        .strip_prefix("Ljava/lang/Comparable<")?
        .strip_suffix(">;")?;
    // FieldType can express class and array types, but not parameterized arguments,
    // type variables, or wildcards. A primitive may only occur inside an array.
    if !arg.starts_with(['L', '[']) || arg.contains(['<', '>']) {
        return None;
    }
    // ClassTypeSignature separates inner classes with '.', descriptors use '$'.
    if arg.contains('.') {
        parse_field_descriptor(&arg.replace('.', "$")).ok()
    } else {
        parse_field_descriptor(arg).ok()
    }
}

/// End of a type or a formal parameter list, skipping nested type arguments.
fn top_level_end(signature: &str, delimiter: u8) -> Option<usize> {
    let mut depth = 0usize;
    for (i, b) in signature.bytes().enumerate() {
        match b {
            b'<' => depth += 1,
            b'>' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        if b == delimiter && depth == 0 {
            return Some(i + 1);
        }
    }
    None
}

fn skip_formals(signature: &str) -> Option<&str> {
    if signature.starts_with('<') {
        signature.get(top_level_end(signature, b'>')?..)
    } else {
        Some(signature)
    }
}

/// Split one type off the front of a signature. Only the outer type boundaries matter.
fn take_type(signature: &str) -> Option<(&str, &str)> {
    let element = signature.trim_start_matches('[');
    let n = match element.as_bytes().first()? {
        b'L' | b'T' => top_level_end(element, b';')?,
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => 1,
        b'V' if element.len() == signature.len() => 1,
        _ => return None,
    };
    Some(signature.split_at(signature.len() - element.len() + n))
}

fn class_argument(signature: &str) -> Option<FieldType> {
    // Ignore mentions of Comparable in formal bounds, the superclass and other interfaces'
    // type arguments. The erased interface table tells us this class implements it directly.
    let (_, mut interfaces) = take_type(skip_formals(signature)?)?;
    while !interfaces.is_empty() {
        let (iface, rest) = take_type(interfaces)?;
        if iface.starts_with("Ljava/lang/Comparable<") {
            return declared_argument(iface);
        }
        interfaces = rest;
    }
    None
}

/// Concrete Comparable arguments for each parameter and the result of a method Signature.
pub(crate) fn method_arguments(
    signature: &str,
) -> Option<(Vec<Option<FieldType>>, Option<FieldType>)> {
    let mut rest = skip_formals(signature)?.strip_prefix('(')?;
    let mut params = Vec::new();
    while !rest.starts_with(')') {
        let (param, next) = take_type(rest)?;
        if param == "V" {
            return None;
        }
        params.push(declared_argument(param));
        rest = next;
    }
    let (ret, throws) = take_type(&rest[1..])?;
    if !throws.is_empty() && !throws.starts_with('^') {
        return None;
    }
    Some((params, declared_argument(ret)))
}

/// Prefer the declared interface argument to evidence from an erased forwarding method.
pub(crate) fn argument(cf: &ClassFile, methods: &[IrMethod]) -> Option<FieldType> {
    if !cf.interfaces.iter().any(|iface| iface == COMPARABLE) {
        return None;
    }
    if let Some(signature) = &cf.signature {
        return class_argument(signature);
    }
    // The obfuscator strips both Signature and ACC_BRIDGE and can give the delegate
    // an extra dummy parameter. A straight forwarding call still checks the exact type.
    let bridge = methods
        .iter()
        .find(|m| !m.is_static && is_erased_compare(&m.method_name, &m.descriptor))?;
    let [block] = bridge.blocks.as_slice() else {
        return None;
    };
    if !block.stmts.is_empty() || !block.exception_edges.is_empty() {
        return None;
    }
    let IrTerminator::Return(Some(expr)) = &block.terminator else {
        return None;
    };
    forwarded_argument(expr, &cf.this_class)
}

fn forwarded_argument(expr: &IrExpr, owner: &str) -> Option<FieldType> {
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
    for (param, arg) in descriptor.params.into_iter().zip(args) {
        if let IrExpr::CheckCast {
            expr: operand,
            target,
        } = arg
        {
            if result.is_some()
                || !matches!(operand.as_ref(), IrExpr::Local(lv, _) if lv.slot == 1)
                || !matches!(param, FieldType::Object(_) | FieldType::Array(_))
                || IrType::from_field_type(&param) != *target
            {
                return None;
            }
            result = Some(param);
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
    result
}

impl MethodEmitCtx<'_> {
    /// Java permits a raw Comparable at a parameterized field, argument or return. Its
    /// operand is checked inside compareTo, so any assertion at this boundary is type-only.
    pub(crate) fn emit_member_value(
        &mut self,
        expr: &IrExpr,
        ft: &FieldType,
        operand: Option<&FieldType>,
    ) -> Result<String> {
        let Some(operand) = operand else {
            return self.emit_expr_as_field_type(expr, ft);
        };
        if self.accepts_comparison_operand(expr, operand) {
            return self.emit_expr(expr);
        }
        let v = self.emit_expr(expr)?;
        let ty = comparable_value_type(
            operand,
            self.expr_is_ts_non_null(expr),
            self.resolver,
            self.internal_classes,
            self.imports,
        );
        let src = self.actual_ts_ir_type(expr);
        if matches!(src, IrType::Ref(c) if c == COMPARABLE || c == "java/lang/Object") {
            Ok(format!("({v} as {ty})"))
        } else {
            Ok(format!("({v} as unknown as {ty})"))
        }
    }

    fn accepts_comparison_operand(&self, expr: &IrExpr, operand: &FieldType) -> bool {
        let declared = match expr {
            IrExpr::Null => return true,
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => {
                return self.accepts_comparison_operand(then_expr, operand)
                    && self.accepts_comparison_operand(else_expr, operand);
            }
            IrExpr::Local(lv, _) => self.readonly_params.get(lv).and_then(|&idx| {
                self.generics
                    .comparable_members
                    .methods
                    .get(&self.method_key())?
                    .params[idx]
                    .as_ref()
            }),
            IrExpr::GetField { field, .. } | IrExpr::GetStatic { field, .. } => {
                self.generics.comparable_field(field)
            }
            IrExpr::Invoke { method, .. } => self
                .generics
                .comparable_method(method)
                .and_then(|s| s.result.as_ref()),
            _ => None,
        };
        let actual = self.actual_ts_ir_type(expr);
        let known = declared.cloned().or_else(|| {
            let IrType::Ref(c) = actual else { return None };
            if let Some(arg) = self.generics.comparable_args.get(&c) {
                return Some(arg.clone());
            }
            if c != COMPARABLE
                && !self.internal_classes.contains(&c)
                && self.is_subclass_of(&c, COMPARABLE)
            {
                return Some(FieldType::Object(c));
            }
            None
        });
        known.is_some_and(|accepts| {
            self.is_ir_assignable(
                &IrType::from_field_type(operand),
                &IrType::from_field_type(&accepts),
            )
        })
    }
}

/// Java strings implement Comparable but are primitive strings in the emitted client.
/// Only value positions that can hold a string need the runtime's broader type.
pub(crate) fn comparable_type(
    arg: Option<&FieldType>,
    allow_java_string: bool,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    imports.use_jdk_type(COMPARABLE);
    let name = imports.jdk_symbol(COMPARABLE);
    let ty = arg.map_or_else(
        || "unknown".to_string(),
        |ft| non_null_field_type_to_ts(ft, resolver, internal_classes, imports),
    );
    if allow_java_string && matches!(ty.as_str(), "unknown" | "string") {
        format!("{name}.Value<{ty}>")
    } else {
        format!("{name}<{ty}>")
    }
}

pub(crate) fn comparable_value_type(
    arg: &FieldType,
    non_null: bool,
    resolver: &NameResolver,
    internal_classes: &BTreeSet<String>,
    imports: &mut ImportCollector,
) -> String {
    let ty = comparable_type(Some(arg), true, resolver, internal_classes, imports);
    if non_null { ty } else { format!("{ty} | null") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::MemberRef;
    use lazarus_ir::{LocalVar, TypeBucket};

    #[test]
    fn reads_only_top_level_interfaces_and_concrete_arguments() {
        let class = "<T::Ljava/lang/Comparable<LBound;>;>LHolder<Ljava/lang/Comparable<LNested;>;>;Ljava/lang/Comparable<[I>;";
        assert_eq!(class_argument(class), parse_field_descriptor("[I").ok());
        let raw = "<T::Ljava/lang/Comparable<LBound;>;>LHolder<Ljava/lang/Comparable<LNested;>;>;Ljava/lang/Comparable;";
        assert_eq!(class_argument(raw), None);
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
            forwarded_argument(&call, "Entry"),
            Some(FieldType::Object("Element".into()))
        );
        assert_eq!(forwarded_argument(&call, "Other"), None);
        let call = delegate("(LElement;)I", vec![cast(2)]);
        assert_eq!(forwarded_argument(&call, "Entry"), None);
        let call = delegate("(Ljava/lang/Object;)I", vec![cast(1)]);
        assert_eq!(forwarded_argument(&call, "Entry"), None);
        let call = delegate("(LElement;LElement;)I", vec![cast(1), cast(1)]);
        assert_eq!(forwarded_argument(&call, "Entry"), None);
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
