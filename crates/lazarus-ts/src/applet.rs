use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;

use lazarus_classfile::{ClassFile, ConstantPoolEntry, Instruction, MemberRef};
use lazarus_ir::{
    BinOp, ClassHierarchy, CmpOp, InvokeKind, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator,
    LocalVar, StackReg, StaticFieldKey, TypeBucket, deobfuscate_method, find_zkm_flow_flags,
    fold_constant_int_arrays, lift_method,
};
use lazarus_mapping::{AppletParam, MappingSet};

use crate::fields::{children, stmt_exprs, term_exprs};

pub(crate) type Parameters = BTreeMap<String, AppletParam>;

type WrapperMap = HashMap<(String, String, String), usize>;

fn is_get_parameter(method: &MemberRef, hierarchy: &ClassHierarchy) -> bool {
    method.name == "getParameter"
        && method.descriptor == "(Ljava/lang/String;)Ljava/lang/String;"
        && (hierarchy.is_subclass(&method.owner, "java/applet/Applet")
            || method.owner == "java/applet/AppletStub")
}

fn find_get_parameter_wrappers(lifted: &[Vec<IrMethod>], hierarchy: &ClassHierarchy) -> WrapperMap {
    let mut wrappers = WrapperMap::new();
    for m in lifted.iter().flatten() {
        if !m.is_static || m.blocks.is_empty() || m.blocks.len() > 8 {
            continue;
        }
        if !m.descriptor.ends_with(")Ljava/lang/String;") {
            continue;
        }
        let mut matched_param: Option<usize> = None;
        let mut saw_ret = false;
        let mut ok = true;
        for b in &m.blocks {
            if let IrTerminator::Return(Some(expr)) = &b.terminator {
                saw_ret = true;
                let inner = strip_casts(expr);
                if let IrExpr::Invoke { method, args, .. } = inner
                    && is_get_parameter(method, hierarchy)
                    && let [arg0] = args.as_slice()
                    && let IrExpr::Local(
                        LocalVar {
                            slot,
                            bucket: TypeBucket::Ref,
                        },
                        _,
                    ) = strip_casts(arg0)
                    && let Some(pi) = m.params.iter().position(|p| p.slot == *slot)
                {
                    match matched_param {
                        None => matched_param = Some(pi),
                        Some(prev) if prev == pi => {}
                        Some(_) => {
                            ok = false;
                            break;
                        }
                    }
                } else {
                    ok = false;
                    break;
                }
            }
        }
        if ok
            && saw_ret
            && let Some(pi) = matched_param
        {
            wrappers.insert(
                (
                    m.class_name.clone(),
                    m.method_name.clone(),
                    m.descriptor.clone(),
                ),
                pi,
            );
        }
    }
    wrappers
}

fn match_get_parameter_key<'a>(
    expr: &'a IrExpr,
    hierarchy: &ClassHierarchy,
    wrappers: &WrapperMap,
) -> Option<&'a IrExpr> {
    let IrExpr::Invoke {
        kind, method, args, ..
    } = strip_casts(expr)
    else {
        return None;
    };
    if is_get_parameter(method, hierarchy) && args.len() == 1 {
        return Some(&args[0]);
    }
    if *kind == InvokeKind::Static
        && let Some(&pi) = wrappers.get(&(
            method.owner.clone(),
            method.name.clone(),
            method.descriptor.clone(),
        ))
        && let Some(arg) = args.get(pi)
    {
        return Some(arg);
    }
    None
}

fn strip_casts(mut expr: &IrExpr) -> &IrExpr {
    while let IrExpr::CheckCast { expr: inner, .. } = expr {
        expr = inner;
    }
    expr
}

fn unwrap_trim(mut expr: &IrExpr) -> &IrExpr {
    loop {
        expr = strip_casts(expr);
        if let IrExpr::Invoke {
            method,
            receiver: Some(recv),
            args,
            ..
        } = expr
            && method.owner == "java/lang/String"
            && method.name == "trim"
            && method.descriptor == "()Ljava/lang/String;"
            && args.is_empty()
        {
            expr = recv;
        } else {
            return expr;
        }
    }
}

fn is_numeric_parse(method: &MemberRef) -> bool {
    matches!(
        (
            method.owner.as_str(),
            method.name.as_str(),
            method.descriptor.as_str(),
        ),
        (
            "java/lang/Integer",
            "parseInt",
            "(Ljava/lang/String;)I" | "(Ljava/lang/String;I)I"
        ) | (
            "java/lang/Integer",
            "valueOf",
            "(Ljava/lang/String;)Ljava/lang/Integer;" | "(Ljava/lang/String;I)Ljava/lang/Integer;",
        ) | (
            "java/lang/Integer",
            "decode",
            "(Ljava/lang/String;)Ljava/lang/Integer;"
        ) | (
            "java/lang/Long",
            "parseLong",
            "(Ljava/lang/String;)J" | "(Ljava/lang/String;I)J"
        ) | (
            "java/lang/Long",
            "valueOf",
            "(Ljava/lang/String;)Ljava/lang/Long;" | "(Ljava/lang/String;I)Ljava/lang/Long;",
        ) | (
            "java/lang/Long",
            "decode",
            "(Ljava/lang/String;)Ljava/lang/Long;"
        ) | (
            "java/lang/Short",
            "parseShort",
            "(Ljava/lang/String;)S" | "(Ljava/lang/String;I)S"
        ) | (
            "java/lang/Short",
            "valueOf",
            "(Ljava/lang/String;)Ljava/lang/Short;" | "(Ljava/lang/String;I)Ljava/lang/Short;",
        ) | (
            "java/lang/Byte",
            "parseByte",
            "(Ljava/lang/String;)B" | "(Ljava/lang/String;I)B"
        ) | (
            "java/lang/Byte",
            "valueOf",
            "(Ljava/lang/String;)Ljava/lang/Byte;" | "(Ljava/lang/String;I)Ljava/lang/Byte;",
        ) | ("java/lang/Float", "parseFloat", "(Ljava/lang/String;)F")
            | (
                "java/lang/Float",
                "valueOf",
                "(Ljava/lang/String;)Ljava/lang/Float;"
            )
            | ("java/lang/Double", "parseDouble", "(Ljava/lang/String;)D")
            | (
                "java/lang/Double",
                "valueOf",
                "(Ljava/lang/String;)Ljava/lang/Double;"
            )
    )
}

fn is_int_parse_key(expr: &IrExpr) -> Option<&IrExpr> {
    if let IrExpr::Invoke {
        kind: InvokeKind::Static,
        method,
        args,
        ..
    } = strip_casts(expr)
        && method.owner == "java/lang/Integer"
        && method.name == "parseInt"
        && method.descriptor == "(Ljava/lang/String;)I"
        && let [arg0] = args.as_slice()
    {
        return Some(arg0);
    }
    None
}

fn is_int_to_string(expr: &IrExpr) -> Option<VarId> {
    if let IrExpr::Invoke {
        kind: InvokeKind::Static,
        method,
        args,
        ..
    } = strip_casts(expr)
        && ((method.owner == "java/lang/Integer"
            && method.name == "toString"
            && method.descriptor == "(I)Ljava/lang/String;")
            || (method.owner == "java/lang/String"
                && method.name == "valueOf"
                && method.descriptor == "(I)Ljava/lang/String;"))
        && let [arg0] = args.as_slice()
    {
        return var_id_of(arg0);
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum VarId {
    Local(LocalVar),
    Temp(u32),
    StackReg(StackReg),
}

fn var_id_of(expr: &IrExpr) -> Option<VarId> {
    match strip_casts(expr) {
        IrExpr::Local(lv, _) => Some(VarId::Local(*lv)),
        IrExpr::Temp(id, _) => Some(VarId::Temp(*id)),
        IrExpr::StackReg(sr, _) => Some(VarId::StackReg(*sr)),
        _ => None,
    }
}

/// Structural key signature used to link `getParameter(k)` with `Integer.parseInt(k)`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum KeyExprSig {
    Var(VarId),
    This(String),
    IntConst(i32),
    StrConst(String),
    GetStatic(String, String, String),
    GetField(Box<KeyExprSig>, String, String, String),
    ArrayLoad(Box<KeyExprSig>, Box<KeyExprSig>),
}

fn key_expr_sig(expr: &IrExpr) -> Option<KeyExprSig> {
    match strip_casts(expr) {
        IrExpr::Local(lv, _) => Some(KeyExprSig::Var(VarId::Local(*lv))),
        IrExpr::Temp(id, _) => Some(KeyExprSig::Var(VarId::Temp(*id))),
        IrExpr::StackReg(sr, _) => Some(KeyExprSig::Var(VarId::StackReg(*sr))),
        IrExpr::This(c) => Some(KeyExprSig::This(c.clone())),
        IrExpr::IntConst(v) => Some(KeyExprSig::IntConst(*v)),
        IrExpr::StringConst(s) => Some(KeyExprSig::StrConst(s.clone())),
        IrExpr::GetStatic { field, .. } => Some(KeyExprSig::GetStatic(
            field.owner.clone(),
            field.name.clone(),
            field.descriptor.clone(),
        )),
        IrExpr::GetField {
            receiver, field, ..
        } => Some(KeyExprSig::GetField(
            Box::new(key_expr_sig(receiver)?),
            field.owner.clone(),
            field.name.clone(),
            field.descriptor.clone(),
        )),
        IrExpr::ArrayLoad { array, index, .. } => Some(KeyExprSig::ArrayLoad(
            Box::new(key_expr_sig(array)?),
            Box::new(key_expr_sig(index)?),
        )),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyState {
    Unset,
    Exact(String),
    Top,
}

impl KeyState {
    fn join(&self, other: &Self) -> Self {
        match (self, other) {
            (KeyState::Unset, x) | (x, KeyState::Unset) => x.clone(),
            (KeyState::Exact(a), KeyState::Exact(b)) if a == b => KeyState::Exact(a.clone()),
            _ => KeyState::Top,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ValSource {
    Const(String),
    DynamicKey(KeyExprSig),
    IntKeyVar(VarId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ValInfo {
    source: ValSource,
    refined_key: KeyState,
    non_empty: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ValSlot {
    Present(ValInfo),
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum KeyVarSlot {
    ParsedFrom(KeyExprSig),
    Conflict,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ParamFlowState {
    vals: HashMap<VarId, ValSlot>,
    key_vars: HashMap<VarId, KeyVarSlot>,
    int_vals: HashMap<VarId, KeyState>,
}

impl ParamFlowState {
    fn join_from(&mut self, other: &Self) -> bool {
        let mut changed = false;
        let all_val_keys: HashSet<VarId> =
            self.vals.keys().chain(other.vals.keys()).copied().collect();
        for v in all_val_keys {
            let next = match (self.vals.get(&v), other.vals.get(&v)) {
                (Some(ValSlot::Conflict), _) | (_, Some(ValSlot::Conflict)) => ValSlot::Conflict,
                (Some(ValSlot::Present(a)), Some(ValSlot::Present(b))) if a.source == b.source => {
                    ValSlot::Present(ValInfo {
                        source: a.source.clone(),
                        refined_key: a.refined_key.join(&b.refined_key),
                        non_empty: a.non_empty && b.non_empty,
                    })
                }
                _ => ValSlot::Conflict,
            };
            if self.vals.get(&v) != Some(&next) {
                self.vals.insert(v, next);
                changed = true;
            }
        }
        let all_kv_keys: HashSet<VarId> = self
            .key_vars
            .keys()
            .chain(other.key_vars.keys())
            .copied()
            .collect();
        for v in all_kv_keys {
            let next = match (self.key_vars.get(&v), other.key_vars.get(&v)) {
                (Some(KeyVarSlot::ParsedFrom(a)), Some(KeyVarSlot::ParsedFrom(b))) if a == b => {
                    KeyVarSlot::ParsedFrom(a.clone())
                }
                _ => KeyVarSlot::Conflict,
            };
            if self.key_vars.get(&v) != Some(&next) {
                self.key_vars.insert(v, next);
                changed = true;
            }
        }
        let all_iv_keys: HashSet<VarId> = self
            .int_vals
            .keys()
            .chain(other.int_vals.keys())
            .copied()
            .collect();
        for v in all_iv_keys {
            let next = match (self.int_vals.get(&v), other.int_vals.get(&v)) {
                (Some(a), Some(b)) => a.join(b),
                _ => KeyState::Top,
            };
            if self.int_vals.get(&v) != Some(&next) {
                self.int_vals.insert(v, next);
                changed = true;
            }
        }
        changed
    }

    fn refine_key_sig(&mut self, sig: &KeyExprSig, key_str: &str) {
        for slot in self.vals.values_mut() {
            if let ValSlot::Present(info) = slot
                && matches!(&info.source, ValSource::DynamicKey(s) if s == sig)
            {
                info.refined_key = KeyState::Exact(key_str.to_string());
            }
        }
    }

    fn refine_key_var(&mut self, var: VarId, key_str: &str) {
        self.int_vals
            .insert(var, KeyState::Exact(key_str.to_string()));
        if let Some(KeyVarSlot::ParsedFrom(sig)) = self.key_vars.get(&var).cloned() {
            self.refine_key_sig(&sig, key_str);
        }
        for slot in self.vals.values_mut() {
            if let ValSlot::Present(info) = slot
                && matches!(info.source, ValSource::IntKeyVar(iv) if iv == var)
            {
                info.refined_key = KeyState::Exact(key_str.to_string());
            }
        }
    }

    fn mark_non_empty(&mut self, var: VarId) {
        if let Some(ValSlot::Present(info)) = self.vals.get_mut(&var) {
            info.non_empty = true;
        }
    }
}

/// Unwraps `expr ^ -1` (bitwise NOT) if present, returning `(inner, inverted)`.
fn strip_bitnot(expr: &IrExpr) -> (&IrExpr, bool) {
    if let IrExpr::BinOp {
        op: BinOp::IXor,
        lhs,
        rhs,
        ..
    } = expr
    {
        if matches!(rhs.as_ref(), IrExpr::IntConst(-1)) {
            return (lhs.as_ref(), true);
        }
        if matches!(lhs.as_ref(), IrExpr::IntConst(-1)) {
            return (rhs.as_ref(), true);
        }
    }
    (expr, false)
}

fn match_string_length_var(expr: &IrExpr) -> Option<VarId> {
    if let IrExpr::Invoke {
        method,
        receiver: Some(recv),
        args,
        ..
    } = strip_casts(expr)
        && method.owner == "java/lang/String"
        && method.name == "length"
        && method.descriptor == "()I"
        && args.is_empty()
    {
        return var_id_of(recv);
    }
    None
}

fn match_string_is_empty_var(expr: &IrExpr) -> Option<VarId> {
    if let IrExpr::Invoke {
        method,
        receiver: Some(recv),
        args,
        ..
    } = strip_casts(expr)
        && method.owner == "java/lang/String"
        && method.name == "isEmpty"
        && method.descriptor == "()Z"
        && args.is_empty()
    {
        return var_id_of(recv);
    }
    None
}

fn match_string_equals_empty_var(expr: &IrExpr) -> Option<VarId> {
    if let IrExpr::Invoke {
        method,
        receiver: Some(recv),
        args,
        ..
    } = strip_casts(expr)
        && method.owner == "java/lang/String"
        && (method.name == "equals" || method.name == "equalsIgnoreCase")
        && let [arg0] = args.as_slice()
    {
        if matches!(strip_casts(arg0), IrExpr::StringConst(s) if s.is_empty()) {
            return var_id_of(recv);
        }
        if matches!(strip_casts(recv), IrExpr::StringConst(s) if s.is_empty()) {
            return var_id_of(arg0);
        }
    }
    None
}

fn flip_cmp_op(op: CmpOp) -> CmpOp {
    match op {
        CmpOp::Eq => CmpOp::Eq,
        CmpOp::Ne => CmpOp::Ne,
        CmpOp::Lt => CmpOp::Gt,
        CmpOp::Le => CmpOp::Ge,
        CmpOp::Gt => CmpOp::Lt,
        CmpOp::Ge => CmpOp::Le,
    }
}

fn refine_param_state_from_cond(cond: &IrCondition, want_true: bool, state: &mut ParamFlowState) {
    match cond {
        IrCondition::IntCmp { op, lhs, rhs } => {
            let (expr, eff_op, k) = match (lhs, rhs) {
                (e, IrExpr::IntConst(k)) => (e, *op, *k),
                (IrExpr::IntConst(k), e) => (e, flip_cmp_op(*op), *k),
                _ => return,
            };
            let (inner, inverted) = strip_bitnot(expr);
            let eff_k = if inverted { !k } else { k };
            let eff_op = if inverted {
                match eff_op {
                    CmpOp::Eq => CmpOp::Eq,
                    CmpOp::Ne => CmpOp::Ne,
                    other => flip_cmp_op(other),
                }
            } else {
                eff_op
            };

            // Key equality check (`key_var == K` or `Integer.parseInt(key_expr) == K`).
            if (eff_op == CmpOp::Eq && want_true) || (eff_op == CmpOp::Ne && !want_true) {
                let key_str = eff_k.to_string();
                if let Some(v) = var_id_of(inner) {
                    state.refine_key_var(v, &key_str);
                } else if let Some(k_arg) = is_int_parse_key(inner)
                    && let Some(sig) = key_expr_sig(k_arg)
                {
                    state.refine_key_sig(&sig, &key_str);
                }
            }

            // Empty-string guards (`val.length() > 0`, `!val.isEmpty()`, `!val.equals("")`).
            if let Some(v) = match_string_length_var(inner)
                && matches!(
                    (eff_op, eff_k, want_true),
                    (CmpOp::Gt | CmpOp::Ne, 0, true)
                        | (CmpOp::Ge, 1, true)
                        | (CmpOp::Eq | CmpOp::Le, 0, false)
                        | (CmpOp::Lt, 1, false)
                )
            {
                state.mark_non_empty(v);
            }
            if let Some(v) =
                match_string_is_empty_var(inner).or_else(|| match_string_equals_empty_var(inner))
                && matches!(
                    (eff_op, eff_k, want_true),
                    (CmpOp::Eq, 0, true) | (CmpOp::Ne, 0, false)
                )
            {
                state.mark_non_empty(v);
            }
        }
        IrCondition::And(a, b) if want_true => {
            refine_param_state_from_cond(a, true, state);
            refine_param_state_from_cond(b, true, state);
        }
        IrCondition::Or(a, b) if !want_true => {
            refine_param_state_from_cond(a, false, state);
            refine_param_state_from_cond(b, false, state);
        }
        _ => {}
    }
}

fn scan_numeric_parses_in_expr(
    expr: &IrExpr,
    state: &ParamFlowState,
    hierarchy: &ClassHierarchy,
    wrappers: &WrapperMap,
    out: &mut BTreeSet<String>,
) {
    if let IrExpr::Invoke { method, args, .. } = expr
        && is_numeric_parse(method)
        && let Some(arg0) = args.first()
    {
        let unwrapped = unwrap_trim(arg0);
        if let Some(key_expr) = match_get_parameter_key(unwrapped, hierarchy, wrappers) {
            if let IrExpr::StringConst(name) = strip_casts(key_expr)
                && !name.is_empty()
                && !name.contains(['=', '\r', '\n'])
            {
                out.insert(name.clone());
            }
        } else if let Some(v) = var_id_of(unwrapped)
            && let Some(ValSlot::Present(info)) = state.vals.get(&v)
            && !info.non_empty
        {
            let resolved = match &info.source {
                ValSource::Const(name) => Some(name.clone()),
                ValSource::DynamicKey(_) => match &info.refined_key {
                    KeyState::Exact(name) => Some(name.clone()),
                    _ => None,
                },
                ValSource::IntKeyVar(iv) => match &info.refined_key {
                    KeyState::Exact(name) => Some(name.clone()),
                    _ => match state.int_vals.get(iv) {
                        Some(KeyState::Exact(name)) => Some(name.clone()),
                        _ => None,
                    },
                },
            };
            if let Some(name) = resolved
                && !name.is_empty()
                && !name.contains(['=', '\r', '\n'])
            {
                out.insert(name);
            }
        }
    }
    for child in children(expr) {
        scan_numeric_parses_in_expr(child, state, hierarchy, wrappers, out);
    }
}

fn method_touches_get_parameter(
    method: &IrMethod,
    hierarchy: &ClassHierarchy,
    wrappers: &WrapperMap,
) -> bool {
    fn visit(expr: &IrExpr, hierarchy: &ClassHierarchy, wrappers: &WrapperMap) -> bool {
        if match_get_parameter_key(expr, hierarchy, wrappers).is_some() {
            return true;
        }
        children(expr)
            .into_iter()
            .any(|c| visit(c, hierarchy, wrappers))
    }
    method.blocks.iter().any(|b| {
        b.stmts
            .iter()
            .flat_map(stmt_exprs)
            .chain(term_exprs(&b.terminator))
            .any(|e| visit(e, hierarchy, wrappers))
    })
}

fn collect_numeric_params_in_method(
    method: &IrMethod,
    hierarchy: &ClassHierarchy,
    wrappers: &WrapperMap,
    out: &mut BTreeSet<String>,
) {
    if method.blocks.is_empty() || !method_touches_get_parameter(method, hierarchy, wrappers) {
        return;
    }

    let id_to_idx: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let catches_nfe: Vec<bool> = method
        .blocks
        .iter()
        .map(|b| {
            b.exception_edges
                .iter()
                .any(|edge| edge.catch_type.as_deref() == Some("java/lang/NumberFormatException"))
        })
        .collect();

    let n = method.blocks.len();
    let mut in_state: Vec<Option<ParamFlowState>> = vec![None; n];
    in_state[0] = Some(ParamFlowState::default());

    let step_stmt = |s: &IrStmt, state: &mut ParamFlowState| {
        let (dst, value) = match s {
            IrStmt::AssignLocal { dst, value } => (VarId::Local(*dst), value),
            IrStmt::AssignTemp { id, value, .. } => (VarId::Temp(*id), value),
            IrStmt::AssignStackReg { reg, value, .. } => (VarId::StackReg(*reg), value),
            _ => return,
        };
        if let Some(key_expr) = match_get_parameter_key(value, hierarchy, wrappers) {
            let info = if let IrExpr::StringConst(name) = strip_casts(key_expr) {
                ValInfo {
                    source: ValSource::Const(name.clone()),
                    refined_key: KeyState::Exact(name.clone()),
                    non_empty: false,
                }
            } else if let Some(iv) = is_int_to_string(key_expr) {
                let rk = state.int_vals.get(&iv).cloned().unwrap_or(KeyState::Unset);
                ValInfo {
                    source: ValSource::IntKeyVar(iv),
                    refined_key: rk,
                    non_empty: false,
                }
            } else if let Some(sig) = key_expr_sig(key_expr) {
                ValInfo {
                    source: ValSource::DynamicKey(sig),
                    refined_key: KeyState::Top,
                    non_empty: false,
                }
            } else {
                state.vals.insert(dst, ValSlot::Conflict);
                state.key_vars.remove(&dst);
                state.int_vals.remove(&dst);
                return;
            };
            state.vals.insert(dst, ValSlot::Present(info));
            state.key_vars.remove(&dst);
            state.int_vals.remove(&dst);
            return;
        }
        if let Some(src) = var_id_of(value) {
            if let Some(vs) = state.vals.get(&src).cloned() {
                state.vals.insert(dst, vs);
            } else {
                state.vals.remove(&dst);
            }
            if let Some(kv) = state.key_vars.get(&src).cloned() {
                state.key_vars.insert(dst, kv);
            } else {
                state.key_vars.remove(&dst);
            }
            if let Some(iv) = state.int_vals.get(&src).cloned() {
                state.int_vals.insert(dst, iv);
            } else {
                state.int_vals.remove(&dst);
            }
            return;
        }
        state.vals.remove(&dst);
        if let Some(k_arg) = is_int_parse_key(value)
            && let Some(sig) = key_expr_sig(k_arg)
        {
            state.key_vars.insert(dst, KeyVarSlot::ParsedFrom(sig));
            state.int_vals.insert(dst, KeyState::Top);
        } else if let IrExpr::IntConst(k) = strip_casts(value) {
            state.key_vars.remove(&dst);
            state.int_vals.insert(dst, KeyState::Exact(k.to_string()));
        } else {
            state.key_vars.remove(&dst);
            state.int_vals.remove(&dst);
        }
    };

    let merge_edge = |target_id: u32,
                      edge_state: &ParamFlowState,
                      in_state: &mut [Option<ParamFlowState>]|
     -> bool {
        let Some(&ti) = id_to_idx.get(&target_id) else {
            return false;
        };
        match &mut in_state[ti] {
            None => {
                in_state[ti] = Some(edge_state.clone());
                true
            }
            Some(existing) => existing.join_from(edge_state),
        }
    };

    let max_iters = n * 4 + 32;
    for _ in 0..max_iters {
        let mut changed = false;
        for bi in 0..n {
            let Some(mut cur) = in_state[bi].clone() else {
                continue;
            };
            let b = &method.blocks[bi];
            for s in &b.stmts {
                step_stmt(s, &mut cur);
            }
            match &b.terminator {
                IrTerminator::Goto(t) => {
                    changed |= merge_edge(*t, &cur, &mut in_state);
                }
                IrTerminator::CondBranch {
                    cond,
                    true_target,
                    false_target,
                } => {
                    let mut ts = cur.clone();
                    refine_param_state_from_cond(cond, true, &mut ts);
                    changed |= merge_edge(*true_target, &ts, &mut in_state);
                    let mut fs = cur;
                    refine_param_state_from_cond(cond, false, &mut fs);
                    changed |= merge_edge(*false_target, &fs, &mut in_state);
                }
                IrTerminator::Switch {
                    expr,
                    cases,
                    default_target,
                } => {
                    let (inner, inverted) = strip_bitnot(expr);
                    let sw_var = var_id_of(inner);
                    let sw_sig = is_int_parse_key(inner).and_then(key_expr_sig);
                    for &(case_val, target) in cases {
                        let eff_val = if inverted { !case_val } else { case_val };
                        let key_str = eff_val.to_string();
                        let mut cs = cur.clone();
                        if let Some(v) = sw_var {
                            cs.refine_key_var(v, &key_str);
                        } else if let Some(ref sig) = sw_sig {
                            cs.refine_key_sig(sig, &key_str);
                        }
                        changed |= merge_edge(target, &cs, &mut in_state);
                    }
                    changed |= merge_edge(*default_target, &cur, &mut in_state);
                }
                IrTerminator::Return(_) | IrTerminator::Throw(_) | IrTerminator::Unreachable => {}
            }
        }
        if !changed {
            break;
        }
    }

    // Final pass with converged states: collect all unguarded numeric parses.
    for bi in 0..n {
        if catches_nfe[bi] {
            continue;
        }
        let Some(mut cur) = in_state[bi].clone() else {
            continue;
        };
        let b = &method.blocks[bi];
        for s in &b.stmts {
            for e in stmt_exprs(s) {
                scan_numeric_parses_in_expr(e, &cur, hierarchy, wrappers, out);
            }
            step_stmt(s, &mut cur);
        }
        for e in term_exprs(&b.terminator) {
            scan_numeric_parses_in_expr(e, &cur, hierarchy, wrappers, out);
        }
    }
}

/// Collects applet parameter names whose value from `Applet.getParameter(...)` is passed directly
/// to `Integer.parseInt` / `Long.parseLong` (etc.) without an empty-string guard or
/// `NumberFormatException` handler.
pub(crate) fn collect_numeric_params(
    lifted: &[Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) -> BTreeSet<String> {
    let wrappers = find_get_parameter_wrappers(lifted, hierarchy);
    let mut out = BTreeSet::new();
    for m in lifted.iter().flatten() {
        collect_numeric_params_in_method(m, hierarchy, &wrappers, &mut out);
    }
    out
}

/// Discover numeric applet parameter names directly from classfiles (without running full
/// decompilation) -- useful for auditing and repairing `jav_config.ws` files.
pub fn discover_numeric_applet_parameters(
    classes: &[ClassFile],
) -> crate::Result<BTreeSet<String>> {
    let hierarchy = ClassHierarchy::from_classes(classes);
    let internal: BTreeSet<String> = classes.iter().map(|cf| cf.this_class.clone()).collect();
    let mut lifted: Vec<Vec<IrMethod>> = Vec::with_capacity(classes.len());
    let mut read_static_zi: HashSet<StaticFieldKey> = HashSet::new();
    for cf in classes {
        let pool = &cf.constant_pool;
        let has_get_param = pool
            .entries
            .iter()
            .any(|entry| matches!(entry, ConstantPoolEntry::Utf8(name) if name == "getParameter"));
        let is_applet = hierarchy.is_subclass(&cf.this_class, "java/applet/Applet");
        if !has_get_param && !is_applet {
            lifted.push(Vec::new());
            continue;
        }
        let mut cls_irs = Vec::new();
        for method in &cf.methods {
            let Some(code) = &method.code else { continue };
            let relevant = method.name == "<clinit>"
                || (is_applet && method.name == "init")
                || (has_get_param
                    && (method.name == "init"
                        || code.instructions.iter().any(|ins| {
                            let index = match ins.op {
                                Instruction::InvokeVirtual(i)
                                | Instruction::InvokeSpecial(i)
                                | Instruction::InvokeInterface { index: i, .. } => i,
                                _ => return false,
                            };
                            pool.method_ref(index)
                                .is_ok_and(|m| is_get_parameter(&m, &hierarchy))
                        })));
            if relevant {
                for ins in &code.instructions {
                    if let Instruction::GetStatic(idx) = ins.op
                        && let Ok(fref) = pool.field_ref(idx)
                        && (fref.descriptor == "I" || fref.descriptor == "Z")
                    {
                        read_static_zi.insert((fref.owner, fref.name, fref.descriptor));
                    }
                }
                let ir = lift_method(cf, method, &internal, &hierarchy)?;
                cls_irs.push(ir);
            }
        }
        lifted.push(cls_irs);
    }

    // Compute exact ZKM flow flags for any static I/Z fields read by the lifted init methods by
    // also lifting any method in the archive that executes `PutStatic` to one of those fields.
    let flow_flags = if read_static_zi.is_empty() {
        BTreeSet::new()
    } else {
        let mut probe_methods: Vec<IrMethod> = lifted.iter().flatten().cloned().collect();
        let lifted_keys: HashSet<(String, String, String)> = probe_methods
            .iter()
            .map(|m| {
                (
                    m.class_name.clone(),
                    m.method_name.clone(),
                    m.descriptor.clone(),
                )
            })
            .collect();
        for cf in classes {
            let pool = &cf.constant_pool;
            for method in &cf.methods {
                let Some(code) = &method.code else { continue };
                let writes_cand = code.instructions.iter().any(|ins| {
                    if let Instruction::PutStatic(idx) = ins.op
                        && let Ok(fref) = pool.field_ref(idx)
                    {
                        read_static_zi.contains(&(fref.owner, fref.name, fref.descriptor))
                    } else {
                        false
                    }
                });
                if writes_cand
                    && !lifted_keys.contains(&(
                        cf.this_class.clone(),
                        method.name.clone(),
                        method.descriptor.clone(),
                    ))
                    && let Ok(ir) = lift_method(cf, method, &internal, &hierarchy)
                {
                    probe_methods.push(ir);
                }
            }
        }
        find_zkm_flow_flags(classes, &probe_methods)
    };

    for cls_irs in &mut lifted {
        for ir in cls_irs {
            deobfuscate_method(
                ir,
                &flow_flags,
                &Default::default(),
                &Default::default(),
                &hierarchy,
            );
        }
    }
    fold_constant_int_arrays(classes, &mut lifted, &hierarchy);
    for cls_irs in &mut lifted {
        for ir in cls_irs {
            lazarus_ir::simplify_int_obfuscations(ir);
        }
    }
    Ok(collect_numeric_params(&lifted, &hierarchy))
}

/// Fills any empty `param=<name>=` line in `jav_config.ws` with `0` when `<name>` is in
/// `numeric_params`, preventing `NumberFormatException` in `client.init()` when the client does
/// not guard against empty strings. Preserves all other lines and line endings verbatim.
pub fn sanitize_empty_numeric_params(
    original: &[u8],
    numeric_params: &BTreeSet<String>,
) -> (Vec<u8>, Vec<String>) {
    if numeric_params.is_empty() {
        return (original.to_vec(), Vec::new());
    }
    let text = String::from_utf8_lossy(original);
    let mut out = String::with_capacity(text.len() + 16);
    let mut fixed = Vec::new();
    for segment in text.split_inclusive('\n') {
        let (body, ending) = match segment.strip_suffix("\r\n") {
            Some(b) => (b, "\r\n"),
            None => match segment.strip_suffix('\n') {
                Some(b) => (b, "\n"),
                None => (segment, ""),
            },
        };
        let (bom, line) = match body.strip_prefix('\u{feff}') {
            Some(rest) if out.is_empty() => ("\u{feff}", rest),
            _ => ("", body),
        };
        out.push_str(bom);
        if let Some((name, value)) = line.strip_prefix("param=").and_then(|p| p.split_once('='))
            && value.is_empty()
            && numeric_params.contains(name)
        {
            out.push_str("param=");
            out.push_str(name);
            out.push_str("=0");
            fixed.push(name.to_string());
        } else {
            out.push_str(line);
        }
        out.push_str(ending);
    }
    (out.into_bytes(), fixed)
}

fn collect_names(
    method: &IrMethod,
    hierarchy: &ClassHierarchy,
    wrappers: &WrapperMap,
    names: &mut BTreeSet<String>,
) {
    fn visit(
        expr: &IrExpr,
        hierarchy: &ClassHierarchy,
        wrappers: &WrapperMap,
        names: &mut BTreeSet<String>,
    ) {
        if let Some(key_expr) = match_get_parameter_key(expr, hierarchy, wrappers)
            && let IrExpr::StringConst(name) = strip_casts(key_expr)
            && !name.is_empty()
            && !name.contains(['=', '\r', '\n'])
        {
            names.insert(name.clone());
        }
        for child in children(expr) {
            visit(child, hierarchy, wrappers, names);
        }
    }
    for block in &method.blocks {
        for expr in block
            .stmts
            .iter()
            .flat_map(stmt_exprs)
            .chain(term_exprs(&block.terminator))
        {
            visit(expr, hierarchy, wrappers, names);
        }
    }
}

fn resolve_parameters(
    names: BTreeSet<String>,
    mut mapped: Parameters,
    original: Option<&[u8]>,
) -> Parameters {
    let mut common = MappingSet::parse_tsv(include_str!("applet.tsv"))
        .expect("invalid bundled applet parameter table")
        .applet;
    for name in names {
        let starter = common.remove(&name).unwrap_or_default();
        mapped.entry(name).or_insert(starter);
    }
    if let Some(original) = original {
        // The launcher determines presence as well as values. Keep descriptions for absent names.
        for param in mapped.values_mut() {
            param.value = None;
        }
        let text = String::from_utf8_lossy(original);
        for line in text.trim_start_matches('\u{feff}').lines() {
            if let Some((name, value)) = line.strip_prefix("param=").and_then(|p| p.split_once('='))
                && !name.is_empty()
            {
                mapped
                    .entry(name.to_string())
                    .or_insert_with(|| common.remove(name).unwrap_or_default())
                    .value = Some(value.to_string());
            }
        }
    }
    mapped
}

pub(crate) fn from_ir(
    lifted: &[Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
    mapped: &Parameters,
    original: Option<&[u8]>,
) -> Parameters {
    let wrappers = find_get_parameter_wrappers(lifted, hierarchy);
    let mut names = BTreeSet::new();
    for method in lifted.iter().flatten() {
        collect_names(method, hierarchy, &wrappers, &mut names);
    }
    resolve_parameters(names, mapped.clone(), original)
}

/// Discover applet rows for a new mapping without decompiling the whole client.
pub fn discover_applet_parameters(
    classes: &[ClassFile],
    original: Option<&[u8]>,
) -> crate::Result<BTreeMap<String, AppletParam>> {
    let hierarchy = ClassHierarchy::from_classes(classes);
    let internal = classes.iter().map(|cf| cf.this_class.clone()).collect();
    let empty_wrappers = WrapperMap::new();
    let mut names = BTreeSet::new();
    for cf in classes {
        let pool = &cf.constant_pool;
        if !pool
            .entries
            .iter()
            .any(|entry| matches!(entry, ConstantPoolEntry::Utf8(name) if name == "getParameter"))
        {
            continue;
        }
        for method in &cf.methods {
            let Some(code) = &method.code else { continue };
            if code.instructions.iter().any(|ins| {
                let index = match ins.op {
                    Instruction::InvokeVirtual(i)
                    | Instruction::InvokeSpecial(i)
                    | Instruction::InvokeInterface { index: i, .. } => i,
                    _ => return false,
                };
                pool.method_ref(index)
                    .is_ok_and(|method| is_get_parameter(&method, &hierarchy))
            }) {
                let mut ir = lift_method(cf, method, &internal, &hierarchy)?;
                deobfuscate_method(
                    &mut ir,
                    &Default::default(),
                    &Default::default(),
                    &Default::default(),
                    &hierarchy,
                );
                collect_names(&ir, &hierarchy, &empty_wrappers, &mut names);
            }
        }
    }
    let sanitized = match original {
        Some(raw) => {
            let numeric = discover_numeric_applet_parameters(classes)?;
            let (out, _) = sanitize_empty_numeric_params(raw, &numeric);
            Some(out)
        }
        None => None,
    };
    Ok(resolve_parameters(
        names,
        Parameters::new(),
        sanitized.as_deref(),
    ))
}

/// Extracts the plain filename from a `param=image=...` line in `jav_config.ws`, if present
/// (e.g. `http://www.runescape.com/img/game/splash6.gif` -> `splash6.gif`).
pub fn splash_image_filename(original: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(original);
    let mut found = None;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim_end_matches('\r');
        if let Some(value) = line.strip_prefix("param=image=") {
            let trimmed = value.trim();
            let without_query = trimmed.split(['?', '#']).next().unwrap_or("");
            let name = without_query.rsplit('/').next().unwrap_or("");
            if !name.is_empty() && name != "." && name != ".." && !name.contains(['\\', '\0']) {
                found = Some(name.to_string());
            }
        }
    }
    found
}

/// Rewrites any `param=image=...` line in `jav_config.ws` to point to `local_name`, preserving
/// all other lines and line endings verbatim.
pub(crate) fn rewrite_image_param(original: &[u8], local_name: &str) -> Vec<u8> {
    let text = String::from_utf8_lossy(original);
    let mut out = String::with_capacity(text.len());
    for segment in text.split_inclusive('\n') {
        let (body, ending) = match segment.strip_suffix("\r\n") {
            Some(b) => (b, "\r\n"),
            None => match segment.strip_suffix('\n') {
                Some(b) => (b, "\n"),
                None => (segment, ""),
            },
        };
        let (bom, line) = match body.strip_prefix('\u{feff}') {
            Some(rest) if out.is_empty() => ("\u{feff}", rest),
            _ => ("", body),
        };
        out.push_str(bom);
        if line.starts_with("param=image=") {
            out.push_str("param=image=");
            out.push_str(local_name);
        } else {
            out.push_str(line);
        }
        out.push_str(ending);
    }
    out.into_bytes()
}

/// Unset names remain comments so Applet.getParameter still returns Java null for them.
pub(crate) fn config(params: &Parameters) -> String {
    let mut text = String::new();
    for (name, param) in params {
        if let Some(value) = &param.value {
            let _ = writeln!(text, "param={name}={value}");
        } else {
            let _ = writeln!(text, "# param={name}=");
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_uses_only_detected_names_and_explicit_rows() {
        let names = ["free", "lowmem", "nodeid", "portoff", "unknown"]
            .map(String::from)
            .into();
        let mapped = MappingSet::parse_tsv(concat!(
            "kind\tclass\tmember\tdesc\tslot\tstart\tname\tcomment\n",
            "applet\t\t\t\t\t\tlowmem\t\n",
            "applet\t\t\t\t\t\tnodeid=12\t\n",
            "applet\t\t\t\t\t\textra=\t\n",
        ))
        .unwrap();
        assert_eq!(
            config(&resolve_parameters(names, mapped.applet, None)),
            "param=extra=\nparam=free=0\n# param=lowmem=\nparam=nodeid=12\nparam=portoff=0\n# param=unknown=\n"
        );
        assert!(
            config(&resolve_parameters(
                BTreeSet::new(),
                Parameters::new(),
                None
            ))
            .is_empty()
        );
    }

    #[test]
    fn launcher_supplies_dynamic_keys_and_preserves_absence() {
        let names = ["lowmem", "nodeid"].map(String::from).into();
        let original = "\u{feff}param=nodeid=7\r\ncodebase=example\r\nparam=dynamic=\r\nparam=nodeid=14\r\nparam=token=a=b\r\n";
        let params = resolve_parameters(names, Parameters::new(), Some(original.as_bytes()));
        assert_eq!(params["nodeid"].value.as_deref(), Some("14"));
        assert_eq!(params["lowmem"].value, None);
        assert_eq!(params["dynamic"].value.as_deref(), Some(""));
        assert_eq!(params["token"].value.as_deref(), Some("a=b"));
        assert_eq!(params.len(), 4);
    }

    #[test]
    fn splash_image_extracts_filename_and_rewrites_param_preserving_endings() {
        let raw = b"param=centerimage=true\r\nparam=image=http://www.runescape.com/img/game/splash6.gif\r\nparam=boxbgcolor=black\r\n";
        assert_eq!(splash_image_filename(raw).as_deref(), Some("splash6.gif"));
        let rewritten = rewrite_image_param(raw, "splash6.gif");
        assert_eq!(
            rewritten,
            b"param=centerimage=true\r\nparam=image=splash6.gif\r\nparam=boxbgcolor=black\r\n"
        );
        assert_eq!(
            splash_image_filename(
                b"param=image=https://www.runescape.com/img/game/splash2.gif?v=1\n"
            )
            .as_deref(),
            Some("splash2.gif")
        );
        assert_eq!(splash_image_filename(b"param=image=..\n"), None);
        assert_eq!(splash_image_filename(b"param=image=\n"), None);
    }

    fn mk_mref(owner: &str, name: &str, descriptor: &str) -> MemberRef {
        MemberRef {
            owner: owner.to_string(),
            name: name.to_string(),
            descriptor: descriptor.to_string(),
            is_interface: false,
        }
    }

    fn mk_block(
        id: u32,
        stmts: Vec<IrStmt>,
        terminator: IrTerminator,
        exception_edges: Vec<lazarus_ir::BlockExceptionEdge>,
    ) -> lazarus_ir::IrBlock {
        lazarus_ir::IrBlock {
            id,
            start_pc: id * 10,
            stmts,
            terminator,
            exception_edges,
            is_handler_entry: false,
            handler_catch_type: None,
        }
    }

    fn mk_method(
        class_name: &str,
        method_name: &str,
        descriptor: &str,
        is_static: bool,
        params: Vec<lazarus_ir::IrParam>,
        blocks: Vec<lazarus_ir::IrBlock>,
    ) -> IrMethod {
        IrMethod {
            class_name: class_name.to_string(),
            method_name: method_name.to_string(),
            descriptor: descriptor.to_string(),
            is_static,
            params,
            return_type: lazarus_classfile::ReturnType::Void,
            blocks,
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        }
    }

    #[test]
    fn collect_numeric_params_handles_if_chain_switch_wrapper_osrs_and_guards() {
        use lazarus_classfile::FieldType;
        use lazarus_ir::{BlockExceptionEdge, IrParam, IrType};

        let hierarchy = ClassHierarchy::from_classes(&[]);
        let str_ty = IrType::Ref("java/lang/String".to_string());
        let obj_ty = IrType::Ref("java/lang/Object".to_string());
        let applet_ty = IrType::Ref("java/applet/Applet".to_string());

        let get_param = |key: IrExpr| IrExpr::Invoke {
            kind: InvokeKind::Virtual,
            method: mk_mref(
                "java/applet/Applet",
                "getParameter",
                "(Ljava/lang/String;)Ljava/lang/String;",
            ),
            receiver: Some(Box::new(IrExpr::This("java/applet/Applet".to_string()))),
            args: vec![key],
            ret_ty: str_ty.clone(),
        };
        let parse_int = |arg: IrExpr| IrExpr::Invoke {
            kind: InvokeKind::Static,
            method: mk_mref("java/lang/Integer", "parseInt", "(Ljava/lang/String;)I"),
            receiver: None,
            args: vec![arg],
            ret_ty: IrType::Int,
        };
        let parse_long = |arg: IrExpr| IrExpr::Invoke {
            kind: InvokeKind::Static,
            method: mk_mref("java/lang/Long", "parseLong", "(Ljava/lang/String;)J"),
            receiver: None,
            args: vec![arg],
            ret_ty: IrType::Long,
        };

        // 1-hop static wrapper `client.sa(Applet, String) -> String`.
        let wrapper = mk_method(
            "client",
            "sa",
            "(Ljava/applet/Applet;Ljava/lang/String;)Ljava/lang/String;",
            true,
            vec![
                IrParam {
                    slot: 0,
                    field_type: FieldType::Object("java/applet/Applet".to_string()),
                    ir_type: applet_ty.clone(),
                },
                IrParam {
                    slot: 1,
                    field_type: FieldType::Object("java/lang/String".to_string()),
                    ir_type: str_ty.clone(),
                },
            ],
            vec![mk_block(
                0,
                vec![],
                IrTerminator::Return(Some(get_param(IrExpr::Local(
                    LocalVar {
                        slot: 1,
                        bucket: TypeBucket::Ref,
                    },
                    str_ty.clone(),
                )))),
                vec![],
            )],
        );

        let v_desc = LocalVar {
            slot: 1,
            bucket: TypeBucket::Ref,
        };
        let v_val = LocalVar {
            slot: 2,
            bucket: TypeBucket::Ref,
        };
        let v_key = LocalVar {
            slot: 3,
            bucket: TypeBucket::Int,
        };
        let key_field = IrExpr::GetField {
            receiver: Box::new(IrExpr::Local(v_desc, obj_ty.clone())),
            field: mk_mref("Param", "id", "Ljava/lang/String;"),
            ty: str_ty.clone(),
        };
        let val_local = IrExpr::Local(v_val, str_ty.clone());
        let key_local = IrExpr::Local(v_key, IrType::Int);

        // Method 1: ClusterFlutterer-style if/else chain using wrapper `sa`, `~key == -9` (key=8),
        // `key == 10` (Long.parseLong), `key == 1` (string only), `key == 11` (length() > 0 guard),
        // `key == 12` (try/catch NumberFormatException), plus direct `parseInt(getParameter("nodeid"))`.
        let m_if_chain = mk_method(
            "client",
            "init",
            "()V",
            false,
            vec![],
            vec![
                mk_block(
                    0,
                    vec![
                        IrStmt::Expr(parse_int(get_param(IrExpr::StringConst(
                            "nodeid".to_string(),
                        )))),
                        IrStmt::AssignLocal {
                            dst: v_val,
                            value: IrExpr::Invoke {
                                kind: InvokeKind::Static,
                                method: mk_mref(
                                    "client",
                                    "sa",
                                    "(Ljava/applet/Applet;Ljava/lang/String;)Ljava/lang/String;",
                                ),
                                receiver: None,
                                args: vec![
                                    IrExpr::This("java/applet/Applet".to_string()),
                                    key_field.clone(),
                                ],
                                ret_ty: str_ty.clone(),
                            },
                        },
                        IrStmt::AssignLocal {
                            dst: v_key,
                            value: parse_int(key_field.clone()),
                        },
                    ],
                    IrTerminator::CondBranch {
                        cond: IrCondition::IntCmp {
                            op: CmpOp::Eq,
                            lhs: IrExpr::BinOp {
                                op: BinOp::IXor,
                                lhs: Box::new(key_local.clone()),
                                rhs: Box::new(IrExpr::IntConst(-1)),
                                ty: IrType::Int,
                            },
                            rhs: IrExpr::IntConst(-9),
                        },
                        true_target: 1,
                        false_target: 2,
                    },
                    vec![],
                ),
                // Block 1: key == 8 -> unguarded parseInt
                mk_block(
                    1,
                    vec![IrStmt::Expr(parse_int(val_local.clone()))],
                    IrTerminator::Return(None),
                    vec![],
                ),
                // Block 2: check key == 10
                mk_block(
                    2,
                    vec![],
                    IrTerminator::CondBranch {
                        cond: IrCondition::IntCmp {
                            op: CmpOp::Eq,
                            lhs: key_local.clone(),
                            rhs: IrExpr::IntConst(10),
                        },
                        true_target: 3,
                        false_target: 4,
                    },
                    vec![],
                ),
                // Block 3: key == 10 -> unguarded Long.parseLong
                mk_block(
                    3,
                    vec![IrStmt::Expr(parse_long(val_local.clone()))],
                    IrTerminator::Return(None),
                    vec![],
                ),
                // Block 4: check key == 11 (guarded by length() > 0)
                mk_block(
                    4,
                    vec![],
                    IrTerminator::CondBranch {
                        cond: IrCondition::IntCmp {
                            op: CmpOp::Eq,
                            lhs: key_local.clone(),
                            rhs: IrExpr::IntConst(11),
                        },
                        true_target: 5,
                        false_target: 7,
                    },
                    vec![],
                ),
                mk_block(
                    5,
                    vec![],
                    IrTerminator::CondBranch {
                        cond: IrCondition::IntCmp {
                            op: CmpOp::Gt,
                            lhs: IrExpr::Invoke {
                                kind: InvokeKind::Virtual,
                                method: mk_mref("java/lang/String", "length", "()I"),
                                receiver: Some(Box::new(val_local.clone())),
                                args: vec![],
                                ret_ty: IrType::Int,
                            },
                            rhs: IrExpr::IntConst(0),
                        },
                        true_target: 6,
                        false_target: 9,
                    },
                    vec![],
                ),
                mk_block(
                    6,
                    vec![IrStmt::Expr(parse_int(val_local.clone()))],
                    IrTerminator::Return(None),
                    vec![],
                ),
                // Block 7: check key == 12 (caught NumberFormatException)
                mk_block(
                    7,
                    vec![],
                    IrTerminator::CondBranch {
                        cond: IrCondition::IntCmp {
                            op: CmpOp::Eq,
                            lhs: key_local,
                            rhs: IrExpr::IntConst(12),
                        },
                        true_target: 8,
                        false_target: 9,
                    },
                    vec![],
                ),
                mk_block(
                    8,
                    vec![IrStmt::Expr(parse_int(val_local.clone()))],
                    IrTerminator::Return(None),
                    vec![BlockExceptionEdge {
                        catch_type: Some("java/lang/NumberFormatException".to_string()),
                        handler_block: 9,
                    }],
                ),
                mk_block(9, vec![], IrTerminator::Return(None), vec![]),
            ],
        );

        // Method 2: Post-711 `tableswitch(Integer.parseInt(key_field))` directly.
        let m_switch = mk_method(
            "client2",
            "init",
            "()V",
            false,
            vec![],
            vec![
                mk_block(
                    0,
                    vec![IrStmt::AssignLocal {
                        dst: v_val,
                        value: get_param(key_field.clone()),
                    }],
                    IrTerminator::Switch {
                        expr: parse_int(key_field),
                        cases: vec![(5, 1), (7, 2)],
                        default_target: 2,
                    },
                    vec![],
                ),
                mk_block(
                    1,
                    vec![IrStmt::Expr(parse_int(val_local.clone()))],
                    IrTerminator::Return(None),
                    vec![],
                ),
                mk_block(2, vec![], IrTerminator::Return(None), vec![]),
            ],
        );

        // Method 3: OSRS `val = getParameter(Integer.toString(i)); switch (i) { case 14: parseInt(val); }`
        let v_idx = LocalVar {
            slot: 4,
            bucket: TypeBucket::Int,
        };
        let m_osrs = mk_method(
            "client3",
            "init",
            "()V",
            false,
            vec![],
            vec![
                mk_block(
                    0,
                    vec![IrStmt::AssignLocal {
                        dst: v_val,
                        value: get_param(IrExpr::Invoke {
                            kind: InvokeKind::Static,
                            method: mk_mref(
                                "java/lang/Integer",
                                "toString",
                                "(I)Ljava/lang/String;",
                            ),
                            receiver: None,
                            args: vec![IrExpr::Local(v_idx, IrType::Int)],
                            ret_ty: str_ty.clone(),
                        }),
                    }],
                    IrTerminator::Switch {
                        expr: IrExpr::Local(v_idx, IrType::Int),
                        cases: vec![(14, 1), (18, 2)],
                        default_target: 2,
                    },
                    vec![],
                ),
                mk_block(
                    1,
                    vec![IrStmt::Expr(parse_int(val_local))],
                    IrTerminator::Return(None),
                    vec![],
                ),
                mk_block(2, vec![], IrTerminator::Return(None), vec![]),
            ],
        );

        let found =
            collect_numeric_params(&[vec![wrapper, m_if_chain, m_switch, m_osrs]], &hierarchy);
        let expected: BTreeSet<String> = ["5", "8", "10", "14", "nodeid"]
            .into_iter()
            .map(String::from)
            .collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn sanitize_empty_numeric_params_fills_only_empty_numeric_keys() {
        let raw = b"\xef\xbb\xbfparam=1=\r\nparam=5=\r\nparam=6=1\r\nparam=8=\r\nparam=10=0\r\n# param=11=\r\n";
        let numeric: BTreeSet<String> = ["5", "6", "8", "10", "11"]
            .into_iter()
            .map(String::from)
            .collect();
        let (out, fixed) = sanitize_empty_numeric_params(raw, &numeric);
        assert_eq!(fixed, vec!["5".to_string(), "8".to_string()]);
        assert_eq!(
            out,
            b"\xef\xbb\xbfparam=1=\r\nparam=5=0\r\nparam=6=1\r\nparam=8=0\r\nparam=10=0\r\n# param=11=\r\n"
        );
    }
}
