//! Compile-time evaluation of pure ZKM / Jagex string decryptor helpers and propagation of
//! immutable static `String[]` tables (`z[i]` -> `"plaintext"`).

use std::collections::{HashMap, HashSet};

use lazarus_classfile::ClassFile;

use crate::deobf::{MethodKey, StaticFieldKey};
use crate::types::{
    ArrayElemType, BinOp, ClassHierarchy, CmpOp, InvokeKind, IrBlock, IrCondition, IrExpr,
    IrMethod, IrStmt, IrTerminator, LocalVar, StackReg, UnOp,
};

const MAX_HELPER_BLOCKS: usize = 64;
const MAX_EVAL_STEPS: usize = 16_384;
const MAX_ARRAY_LEN: usize = 65_536;

/// Summary of compile-time ZKM string decryption work performed.
#[derive(Debug, Default, Clone)]
pub struct ZkmStringStats {
    pub calls_decrypted: usize,
    pub table_loads_inlined: usize,
    pub single_loads_inlined: usize,
    /// Pure ZKM decryptor helper methods that were evaluated and now have zero remaining callers.
    pub dead_helpers: HashSet<MethodKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HelperKind {
    /// `(Ljava/lang/String;)[C`
    StrToChars,
    /// `([C)Ljava/lang/String;`
    CharsToStr,
    /// `(Ljava/lang/String;)Ljava/lang/String;`
    StrToStr,
}

fn helper_kind(ir: &IrMethod) -> Option<HelperKind> {
    if !ir.is_static || ir.method_name == "<clinit>" {
        return None;
    }
    match ir.descriptor.as_str() {
        "(Ljava/lang/String;)[C" => Some(HelperKind::StrToChars),
        "([C)Ljava/lang/String;" => Some(HelperKind::CharsToStr),
        "(Ljava/lang/String;)Ljava/lang/String;" => Some(HelperKind::StrToStr),
        _ => None,
    }
}

fn expr_is_pure_string_helper_expr(
    e: &IrExpr,
    same_class: &str,
    candidates: &HashSet<MethodKey>,
) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::Local(_, _)
        | IrExpr::Temp(_, _)
        | IrExpr::StackReg(_, _)
        | IrExpr::PostIncLocal { .. } => true,
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            matches!(
                op,
                BinOp::IAdd
                    | BinOp::ISub
                    | BinOp::IMul
                    | BinOp::IDiv
                    | BinOp::IRem
                    | BinOp::IShl
                    | BinOp::IShr
                    | BinOp::IUShr
                    | BinOp::IAnd
                    | BinOp::IOr
                    | BinOp::IXor
            ) && expr_is_pure_string_helper_expr(lhs, same_class, candidates)
                && expr_is_pure_string_helper_expr(rhs, same_class, candidates)
        }
        IrExpr::UnOp { op, operand, .. } => {
            matches!(op, UnOp::INeg | UnOp::I2B | UnOp::I2C | UnOp::I2S)
                && expr_is_pure_string_helper_expr(operand, same_class, candidates)
        }
        IrExpr::ArrayLoad {
            elem: ArrayElemType::Char,
            array,
            index,
        } => {
            expr_is_pure_string_helper_expr(array, same_class, candidates)
                && expr_is_pure_string_helper_expr(index, same_class, candidates)
        }
        IrExpr::ArrayLength(a) => expr_is_pure_string_helper_expr(a, same_class, candidates),
        IrExpr::NewArray {
            elem: ArrayElemType::Char,
            length,
        } => expr_is_pure_string_helper_expr(length, same_class, candidates),
        IrExpr::NewExternal {
            class,
            ctor_desc,
            args,
        } => {
            class == "java/lang/String"
                && ctor_desc == "([C)V"
                && args.len() == 1
                && expr_is_pure_string_helper_expr(&args[0], same_class, candidates)
        }
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if method.owner == "java/lang/String" {
                let recv_ok = receiver
                    .as_deref()
                    .is_some_and(|r| expr_is_pure_string_helper_expr(r, same_class, candidates));
                let args_ok = args
                    .iter()
                    .all(|a| expr_is_pure_string_helper_expr(a, same_class, candidates));
                recv_ok
                    && args_ok
                    && matches!(
                        (method.name.as_str(), method.descriptor.as_str()),
                        ("toCharArray", "()[C")
                            | ("length", "()I")
                            | ("charAt", "(I)C")
                            | ("intern", "()Ljava/lang/String;")
                    )
            } else if *kind == InvokeKind::Static
                && method.owner == same_class
                && receiver.is_none()
            {
                let key = (
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                );
                candidates.contains(&key)
                    && args.len() == 1
                    && expr_is_pure_string_helper_expr(&args[0], same_class, candidates)
            } else {
                false
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_is_pure_string_helper(cond, same_class, candidates)
                && expr_is_pure_string_helper_expr(then_expr, same_class, candidates)
                && expr_is_pure_string_helper_expr(else_expr, same_class, candidates)
        }
        IrExpr::CheckCast { expr, .. } => {
            expr_is_pure_string_helper_expr(expr, same_class, candidates)
        }
        _ => false,
    }
}

fn cond_is_pure_string_helper(
    c: &IrCondition,
    same_class: &str,
    candidates: &HashSet<MethodKey>,
) -> bool {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_is_pure_string_helper_expr(lhs, same_class, candidates)
                && expr_is_pure_string_helper_expr(rhs, same_class, candidates)
        }
        IrCondition::IsNull { expr, .. } => {
            expr_is_pure_string_helper_expr(expr, same_class, candidates)
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_is_pure_string_helper(a, same_class, candidates)
                && cond_is_pure_string_helper(b, same_class, candidates)
        }
    }
}

fn method_is_pure_string_helper(ir: &IrMethod, candidates: &HashSet<MethodKey>) -> bool {
    if ir.blocks.is_empty() || ir.blocks.len() > MAX_HELPER_BLOCKS {
        return false;
    }
    let cls = ir.class_name.as_str();
    for b in &ir.blocks {
        if !b.exception_edges.is_empty() {
            return false;
        }
        for s in &b.stmts {
            let ok = match s {
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::Expr(value) => expr_is_pure_string_helper_expr(value, cls, candidates),
                IrStmt::ArrayStore {
                    elem: ArrayElemType::Char,
                    array,
                    index,
                    value,
                } => {
                    expr_is_pure_string_helper_expr(array, cls, candidates)
                        && expr_is_pure_string_helper_expr(index, cls, candidates)
                        && expr_is_pure_string_helper_expr(value, cls, candidates)
                }
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        let term_ok = match &b.terminator {
            IrTerminator::Goto(_) | IrTerminator::Unreachable => true,
            IrTerminator::CondBranch { cond, .. } => {
                cond_is_pure_string_helper(cond, cls, candidates)
            }
            IrTerminator::Switch { expr, .. } => {
                expr_is_pure_string_helper_expr(expr, cls, candidates)
            }
            IrTerminator::Return(Some(e)) => expr_is_pure_string_helper_expr(e, cls, candidates),
            IrTerminator::Return(None) | IrTerminator::Throw(_) => false,
        };
        if !term_ok {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone)]
enum EvalVal {
    Null,
    Int(i32),
    Str(Vec<u16>),
    CharArr(usize),
}

struct EvalState<'a> {
    helpers: &'a HashMap<MethodKey, &'a IrMethod>,
    arrays: Vec<Vec<u16>>,
    steps: usize,
    depth: usize,
    called: Vec<MethodKey>,
}

impl<'a> EvalState<'a> {
    fn eval_method(&mut self, key: &MethodKey, arg0: EvalVal) -> Option<EvalVal> {
        if self.depth >= 8 {
            return None;
        }
        let ir = *self.helpers.get(key)?;
        self.called.push(key.clone());
        let block_map: HashMap<u32, &IrBlock> = ir.blocks.iter().map(|b| (b.id, b)).collect();
        let mut locals: HashMap<LocalVar, EvalVal> = HashMap::new();
        let mut temps: HashMap<u32, EvalVal> = HashMap::new();
        let mut stacks: HashMap<StackReg, EvalVal> = HashMap::new();
        locals.insert(
            LocalVar {
                slot: 0,
                bucket: crate::types::TypeBucket::Ref,
            },
            arg0,
        );
        self.depth += 1;
        let mut cur = ir.blocks[0].id;
        let res = loop {
            self.steps += 1;
            if self.steps > MAX_EVAL_STEPS {
                break None;
            }
            let b = *block_map.get(&cur)?;
            let mut failed = false;
            for s in &b.stmts {
                self.steps += 1;
                if self.steps > MAX_EVAL_STEPS {
                    failed = true;
                    break;
                }
                match s {
                    IrStmt::AssignLocal { dst, value } => {
                        let Some(v) = self.eval_expr(value, &mut locals, &temps, &stacks) else {
                            failed = true;
                            break;
                        };
                        locals.insert(*dst, v);
                    }
                    IrStmt::AssignTemp { id, value, .. } => {
                        let Some(v) = self.eval_expr(value, &mut locals, &temps, &stacks) else {
                            failed = true;
                            break;
                        };
                        temps.insert(*id, v);
                    }
                    IrStmt::AssignStackReg { reg, value, .. } => {
                        let Some(v) = self.eval_expr(value, &mut locals, &temps, &stacks) else {
                            failed = true;
                            break;
                        };
                        stacks.insert(*reg, v);
                    }
                    IrStmt::ArrayStore {
                        elem: ArrayElemType::Char,
                        array,
                        index,
                        value,
                    } => {
                        let Some(EvalVal::CharArr(aid)) =
                            self.eval_expr(array, &mut locals, &temps, &stacks)
                        else {
                            failed = true;
                            break;
                        };
                        let Some(EvalVal::Int(idx)) =
                            self.eval_expr(index, &mut locals, &temps, &stacks)
                        else {
                            failed = true;
                            break;
                        };
                        let Some(EvalVal::Int(val)) =
                            self.eval_expr(value, &mut locals, &temps, &stacks)
                        else {
                            failed = true;
                            break;
                        };
                        let Ok(uidx) = usize::try_from(idx) else {
                            failed = true;
                            break;
                        };
                        let arr = self.arrays.get_mut(aid)?;
                        if uidx >= arr.len() {
                            failed = true;
                            break;
                        }
                        arr[uidx] = (val & 0xFFFF) as u16;
                    }
                    IrStmt::Expr(e) => {
                        if self.eval_expr(e, &mut locals, &temps, &stacks).is_none() {
                            failed = true;
                            break;
                        }
                    }
                    _ => {
                        failed = true;
                        break;
                    }
                }
            }
            if failed {
                break None;
            }
            match &b.terminator {
                IrTerminator::Goto(next) => cur = *next,
                IrTerminator::CondBranch {
                    cond,
                    true_target,
                    false_target,
                } => {
                    let Some(c) = self.eval_cond(cond, &mut locals, &temps, &stacks) else {
                        break None;
                    };
                    cur = if c { *true_target } else { *false_target };
                }
                IrTerminator::Switch {
                    expr,
                    cases,
                    default_target,
                } => {
                    let Some(EvalVal::Int(v)) = self.eval_expr(expr, &mut locals, &temps, &stacks)
                    else {
                        break None;
                    };
                    cur = cases
                        .iter()
                        .find_map(|&(k, t)| (k == v).then_some(t))
                        .unwrap_or(*default_target);
                }
                IrTerminator::Return(Some(e)) => {
                    break self.eval_expr(e, &mut locals, &temps, &stacks);
                }
                _ => break None,
            }
        };
        self.depth -= 1;
        res
    }

    fn eval_cond(
        &mut self,
        c: &IrCondition,
        locals: &mut HashMap<LocalVar, EvalVal>,
        temps: &HashMap<u32, EvalVal>,
        stacks: &HashMap<StackReg, EvalVal>,
    ) -> Option<bool> {
        match c {
            IrCondition::IntCmp { op, lhs, rhs } => {
                let EvalVal::Int(l) = self.eval_expr(lhs, locals, temps, stacks)? else {
                    return None;
                };
                let EvalVal::Int(r) = self.eval_expr(rhs, locals, temps, stacks)? else {
                    return None;
                };
                Some(match op {
                    CmpOp::Eq => l == r,
                    CmpOp::Ne => l != r,
                    CmpOp::Lt => l < r,
                    CmpOp::Ge => l >= r,
                    CmpOp::Gt => l > r,
                    CmpOp::Le => l <= r,
                })
            }
            IrCondition::IsNull { is_null, expr } => {
                let v = self.eval_expr(expr, locals, temps, stacks)?;
                let nul = matches!(v, EvalVal::Null);
                Some(if *is_null { nul } else { !nul })
            }
            IrCondition::RefCmp { eq, lhs, rhs } => {
                let l = self.eval_expr(lhs, locals, temps, stacks)?;
                let r = self.eval_expr(rhs, locals, temps, stacks)?;
                let same = match (l, r) {
                    (EvalVal::Null, EvalVal::Null) => true,
                    (EvalVal::CharArr(a), EvalVal::CharArr(b)) => a == b,
                    (EvalVal::Null, _) | (_, EvalVal::Null) => false,
                    _ => return None,
                };
                Some(if *eq { same } else { !same })
            }
            IrCondition::And(a, b) => {
                if !self.eval_cond(a, locals, temps, stacks)? {
                    Some(false)
                } else {
                    self.eval_cond(b, locals, temps, stacks)
                }
            }
            IrCondition::Or(a, b) => {
                if self.eval_cond(a, locals, temps, stacks)? {
                    Some(true)
                } else {
                    self.eval_cond(b, locals, temps, stacks)
                }
            }
        }
    }

    fn eval_expr(
        &mut self,
        e: &IrExpr,
        locals: &mut HashMap<LocalVar, EvalVal>,
        temps: &HashMap<u32, EvalVal>,
        stacks: &HashMap<StackReg, EvalVal>,
    ) -> Option<EvalVal> {
        self.steps += 1;
        if self.steps > MAX_EVAL_STEPS {
            return None;
        }
        match e {
            IrExpr::Null => Some(EvalVal::Null),
            IrExpr::IntConst(v) => Some(EvalVal::Int(*v)),
            IrExpr::StringConst(s) => Some(EvalVal::Str(
                lazarus_classfile::mutf8::encode_utf16_keeping_lone_surrogates(s),
            )),
            IrExpr::Local(lv, _) => locals.get(lv).cloned(),
            IrExpr::Temp(id, _) => temps.get(id).cloned(),
            IrExpr::StackReg(sr, _) => stacks.get(sr).cloned(),
            IrExpr::PostIncLocal { var, delta } => {
                let EvalVal::Int(old) = locals.get(var).cloned()? else {
                    return None;
                };
                locals.insert(*var, EvalVal::Int(old.wrapping_add(*delta)));
                Some(EvalVal::Int(old))
            }
            IrExpr::BinOp { op, lhs, rhs, .. } => {
                let EvalVal::Int(l) = self.eval_expr(lhs, locals, temps, stacks)? else {
                    return None;
                };
                let EvalVal::Int(r) = self.eval_expr(rhs, locals, temps, stacks)? else {
                    return None;
                };
                let out = match op {
                    BinOp::IAdd => l.wrapping_add(r),
                    BinOp::ISub => l.wrapping_sub(r),
                    BinOp::IMul => l.wrapping_mul(r),
                    BinOp::IDiv => {
                        if r == 0 {
                            return None;
                        }
                        l.wrapping_div(r)
                    }
                    BinOp::IRem => {
                        if r == 0 {
                            return None;
                        }
                        l.wrapping_rem(r)
                    }
                    BinOp::IShl => l.wrapping_shl((r & 31) as u32),
                    BinOp::IShr => l.wrapping_shr((r & 31) as u32),
                    BinOp::IUShr => ((l as u32).wrapping_shr((r & 31) as u32)) as i32,
                    BinOp::IAnd => l & r,
                    BinOp::IOr => l | r,
                    BinOp::IXor => l ^ r,
                    _ => return None,
                };
                Some(EvalVal::Int(out))
            }
            IrExpr::UnOp { op, operand, .. } => {
                let EvalVal::Int(v) = self.eval_expr(operand, locals, temps, stacks)? else {
                    return None;
                };
                let out = match op {
                    UnOp::INeg => v.wrapping_neg(),
                    UnOp::I2B => (v as i8) as i32,
                    UnOp::I2C => v & 0xFFFF,
                    UnOp::I2S => (v as i16) as i32,
                    _ => return None,
                };
                Some(EvalVal::Int(out))
            }
            IrExpr::NewArray {
                elem: ArrayElemType::Char,
                length,
            } => {
                let EvalVal::Int(len) = self.eval_expr(length, locals, temps, stacks)? else {
                    return None;
                };
                let ulen = usize::try_from(len).ok()?;
                if ulen > MAX_ARRAY_LEN {
                    return None;
                }
                let id = self.arrays.len();
                self.arrays.push(vec![0u16; ulen]);
                Some(EvalVal::CharArr(id))
            }
            IrExpr::ArrayLength(a) => {
                let EvalVal::CharArr(aid) = self.eval_expr(a, locals, temps, stacks)? else {
                    return None;
                };
                let len = i32::try_from(self.arrays.get(aid)?.len()).ok()?;
                Some(EvalVal::Int(len))
            }
            IrExpr::ArrayLoad {
                elem: ArrayElemType::Char,
                array,
                index,
            } => {
                let EvalVal::CharArr(aid) = self.eval_expr(array, locals, temps, stacks)? else {
                    return None;
                };
                let EvalVal::Int(idx) = self.eval_expr(index, locals, temps, stacks)? else {
                    return None;
                };
                let uidx = usize::try_from(idx).ok()?;
                let ch = *self.arrays.get(aid)?.get(uidx)?;
                Some(EvalVal::Int(ch as i32))
            }
            IrExpr::NewExternal {
                class,
                ctor_desc,
                args,
            } if class == "java/lang/String" && ctor_desc == "([C)V" && args.len() == 1 => {
                let EvalVal::CharArr(aid) = self.eval_expr(&args[0], locals, temps, stacks)? else {
                    return None;
                };
                Some(EvalVal::Str(self.arrays.get(aid)?.clone()))
            }
            IrExpr::Invoke {
                kind,
                method,
                receiver,
                args,
                ..
            } => {
                if method.owner == "java/lang/String" {
                    let EvalVal::Str(s) =
                        self.eval_expr(receiver.as_deref()?, locals, temps, stacks)?
                    else {
                        return None;
                    };
                    match (method.name.as_str(), method.descriptor.as_str()) {
                        ("toCharArray", "()[C") => {
                            let id = self.arrays.len();
                            self.arrays.push(s);
                            Some(EvalVal::CharArr(id))
                        }
                        ("length", "()I") => Some(EvalVal::Int(i32::try_from(s.len()).ok()?)),
                        ("charAt", "(I)C") => {
                            let EvalVal::Int(idx) =
                                self.eval_expr(args.first()?, locals, temps, stacks)?
                            else {
                                return None;
                            };
                            let uidx = usize::try_from(idx).ok()?;
                            Some(EvalVal::Int(*s.get(uidx)? as i32))
                        }
                        ("intern", "()Ljava/lang/String;") => Some(EvalVal::Str(s)),
                        _ => None,
                    }
                } else if *kind == InvokeKind::Static && receiver.is_none() && args.len() == 1 {
                    let key = (
                        method.owner.clone(),
                        method.name.clone(),
                        method.descriptor.clone(),
                    );
                    let arg = self.eval_expr(&args[0], locals, temps, stacks)?;
                    self.eval_method(&key, arg)
                } else {
                    None
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                if self.eval_cond(cond, locals, temps, stacks)? {
                    self.eval_expr(then_expr, locals, temps, stacks)
                } else {
                    self.eval_expr(else_expr, locals, temps, stacks)
                }
            }
            IrExpr::CheckCast { expr, .. } => self.eval_expr(expr, locals, temps, stacks),
            _ => None,
        }
    }
}

/// Evaluates a nested pure string-decryptor call tree rooted at `e` (e.g. `z(z(a("...")))`).
fn try_eval_decrypt_call(
    e: &IrExpr,
    helpers: &HashMap<MethodKey, &IrMethod>,
    used_helpers: &mut HashSet<MethodKey>,
) -> Option<String> {
    fn eval_tree(e: &IrExpr, state: &mut EvalState<'_>) -> Option<EvalVal> {
        match e {
            IrExpr::StringConst(s) => Some(EvalVal::Str(
                lazarus_classfile::mutf8::encode_utf16_keeping_lone_surrogates(s),
            )),
            IrExpr::Invoke {
                kind: InvokeKind::Static,
                method,
                receiver: None,
                args,
                ..
            } if args.len() == 1 => {
                let key = (
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                );
                if !state.helpers.contains_key(&key) {
                    return None;
                }
                let inner = eval_tree(&args[0], state)?;
                state.eval_method(&key, inner)
            }
            _ => None,
        }
    }
    let IrExpr::Invoke {
        kind: InvokeKind::Static,
        method,
        receiver: None,
        args,
        ..
    } = e
    else {
        return None;
    };
    if args.len() != 1 {
        return None;
    }
    let key = (
        method.owner.clone(),
        method.name.clone(),
        method.descriptor.clone(),
    );
    if !helpers.contains_key(&key) {
        return None;
    }
    let mut state = EvalState {
        helpers,
        arrays: Vec::new(),
        steps: 0,
        depth: 0,
        called: Vec::new(),
    };
    let EvalVal::Str(units) = eval_tree(e, &mut state)? else {
        return None;
    };
    let plain = lazarus_classfile::mutf8::from_utf16_keeping_lone_surrogates(&units);
    used_helpers.extend(state.called);
    Some(plain)
}

fn rewrite_expr_decrypt(
    e: &mut IrExpr,
    helpers: &HashMap<MethodKey, &IrMethod>,
    used_helpers: &mut HashSet<MethodKey>,
    count: &mut usize,
) {
    if let Some(plain) = try_eval_decrypt_call(e, helpers, used_helpers) {
        *e = IrExpr::StringConst(plain);
        *count += 1;
        return;
    }
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            rewrite_expr_decrypt(lhs, helpers, used_helpers, count);
            rewrite_expr_decrypt(rhs, helpers, used_helpers, count);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => rewrite_expr_decrypt(operand, helpers, used_helpers, count),
        IrExpr::ArrayLoad { array, index, .. } => {
            rewrite_expr_decrypt(array, helpers, used_helpers, count);
            rewrite_expr_decrypt(index, helpers, used_helpers, count);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                rewrite_expr_decrypt(r, helpers, used_helpers, count);
            }
            for a in args {
                rewrite_expr_decrypt(a, helpers, used_helpers, count);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                rewrite_expr_decrypt(a, helpers, used_helpers, count);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            rewrite_cond_decrypt(cond, helpers, used_helpers, count);
            rewrite_expr_decrypt(then_expr, helpers, used_helpers, count);
            rewrite_expr_decrypt(else_expr, helpers, used_helpers, count);
        }
        _ => {}
    }
}

fn rewrite_cond_decrypt(
    c: &mut IrCondition,
    helpers: &HashMap<MethodKey, &IrMethod>,
    used_helpers: &mut HashSet<MethodKey>,
    count: &mut usize,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            rewrite_expr_decrypt(lhs, helpers, used_helpers, count);
            rewrite_expr_decrypt(rhs, helpers, used_helpers, count);
        }
        IrCondition::IsNull { expr, .. } => {
            rewrite_expr_decrypt(expr, helpers, used_helpers, count)
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            rewrite_cond_decrypt(a, helpers, used_helpers, count);
            rewrite_cond_decrypt(b, helpers, used_helpers, count);
        }
    }
}

fn rewrite_method_decrypt(
    ir: &mut IrMethod,
    helpers: &HashMap<MethodKey, &IrMethod>,
    hierarchy: &ClassHierarchy,
    used_helpers: &mut HashSet<MethodKey>,
    decrypted_fields: &mut HashSet<StaticFieldKey>,
    count: &mut usize,
) {
    let is_clinit = ir.method_name == "<clinit>";
    for b in &mut ir.blocks {
        for s in &mut b.stmts {
            match s {
                IrStmt::PutStatic { field, value } => {
                    let before = *count;
                    rewrite_expr_decrypt(value, helpers, used_helpers, count);
                    if is_clinit && *count != before {
                        let fk = (
                            hierarchy
                                .declaring_field_owner(field)
                                .unwrap_or(&field.owner)
                                .to_string(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        );
                        decrypted_fields.insert(fk);
                    }
                }
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::Expr(value)
                | IrStmt::MonitorEnter(value)
                | IrStmt::MonitorExit(value) => {
                    rewrite_expr_decrypt(value, helpers, used_helpers, count)
                }
                IrStmt::PutField {
                    receiver, value, ..
                } => {
                    rewrite_expr_decrypt(receiver, helpers, used_helpers, count);
                    rewrite_expr_decrypt(value, helpers, used_helpers, count);
                }
                IrStmt::ArrayStore {
                    array,
                    index,
                    value,
                    ..
                } => {
                    rewrite_expr_decrypt(array, helpers, used_helpers, count);
                    rewrite_expr_decrypt(index, helpers, used_helpers, count);
                    rewrite_expr_decrypt(value, helpers, used_helpers, count);
                }
            }
        }
        match &mut b.terminator {
            IrTerminator::CondBranch { cond, .. } => {
                rewrite_cond_decrypt(cond, helpers, used_helpers, count)
            }
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => rewrite_expr_decrypt(expr, helpers, used_helpers, count),
            _ => {}
        }
    }
}

fn collect_static_calls_expr(e: &IrExpr, out: &mut HashSet<MethodKey>) {
    match e {
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if *kind == InvokeKind::Static {
                out.insert((
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                ));
            }
            if let Some(r) = receiver {
                collect_static_calls_expr(r, out);
            }
            for a in args {
                collect_static_calls_expr(a, out);
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_static_calls_expr(lhs, out);
            collect_static_calls_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => collect_static_calls_expr(operand, out),
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_static_calls_expr(array, out);
            collect_static_calls_expr(index, out);
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_static_calls_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_static_calls_cond(cond, out);
            collect_static_calls_expr(then_expr, out);
            collect_static_calls_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_static_calls_cond(c: &IrCondition, out: &mut HashSet<MethodKey>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_static_calls_expr(lhs, out);
            collect_static_calls_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_static_calls_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_static_calls_cond(a, out);
            collect_static_calls_cond(b, out);
        }
    }
}

fn collect_static_calls_method(ir: &IrMethod, out: &mut HashSet<MethodKey>) {
    for b in &ir.blocks {
        for s in &b.stmts {
            match s {
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. }
                | IrStmt::PutStatic { value, .. }
                | IrStmt::Expr(value)
                | IrStmt::MonitorEnter(value)
                | IrStmt::MonitorExit(value) => collect_static_calls_expr(value, out),
                IrStmt::PutField {
                    receiver, value, ..
                } => {
                    collect_static_calls_expr(receiver, out);
                    collect_static_calls_expr(value, out);
                }
                IrStmt::ArrayStore {
                    array,
                    index,
                    value,
                    ..
                } => {
                    collect_static_calls_expr(array, out);
                    collect_static_calls_expr(index, out);
                    collect_static_calls_expr(value, out);
                }
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch { cond, .. } => collect_static_calls_cond(cond, out),
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => collect_static_calls_expr(expr, out),
            _ => {}
        }
    }
}

fn expr_is_pure_literal_or_array(e: &IrExpr) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_) => true,
        IrExpr::ArrayInit { elements, .. } => elements.iter().all(expr_is_pure_literal_or_array),
        IrExpr::NewArray { length, .. } => {
            matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
        }
        _ => false,
    }
}

/// Evaluates pure ZKM string decryptor calls across all classes, then propagates immutable
/// `<clinit>`-initialized `String[]` tables (`z[const_idx]` -> `"plaintext"`).
pub fn decode_zkm_strings(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) -> ZkmStringStats {
    let mut stats = ZkmStringStats::default();

    // 1. Identify pure static string-transform helpers per class (fixed point so a helper calling
    //    another pure helper in the same class is accepted).
    let mut qualified_keys: HashSet<MethodKey> = HashSet::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        let mut class_cands: HashSet<MethodKey> = irs
            .iter()
            .filter(|ir| helper_kind(ir).is_some())
            .map(|ir| {
                (
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                )
            })
            .collect();
        if class_cands.is_empty() {
            continue;
        }
        loop {
            let mut next = HashSet::new();
            for ir in irs {
                let key = (
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                );
                if class_cands.contains(&key) && method_is_pure_string_helper(ir, &class_cands) {
                    next.insert(key);
                }
            }
            if next.len() == class_cands.len() {
                qualified_keys.extend(next);
                break;
            }
            class_cands = next;
        }
    }

    if qualified_keys.is_empty() {
        return stats;
    }

    // Clone the small qualified helpers so we can mutate `lifted_by_class` while evaluating them.
    let owned_helpers: Vec<(MethodKey, IrMethod)> = classes
        .iter()
        .zip(lifted_by_class.iter())
        .flat_map(|(cf, irs)| {
            irs.iter().filter_map(|ir| {
                let key = (
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                );
                qualified_keys.contains(&key).then(|| (key, ir.clone()))
            })
        })
        .collect();
    let helper_map: HashMap<MethodKey, &IrMethod> = owned_helpers
        .iter()
        .map(|(k, ir)| (k.clone(), ir))
        .collect();

    // 2. Rewrite decryptor call trees everywhere.
    let mut used_helpers: HashSet<MethodKey> = HashSet::new();
    let mut decrypted_fields: HashSet<StaticFieldKey> = HashSet::new();
    for irs in lifted_by_class.iter_mut() {
        for ir in irs.iter_mut() {
            let key = (
                ir.class_name.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            if qualified_keys.contains(&key) {
                continue;
            }
            let before = stats.calls_decrypted;
            rewrite_method_decrypt(
                ir,
                &helper_map,
                hierarchy,
                &mut used_helpers,
                &mut decrypted_fields,
                &mut stats.calls_decrypted,
            );
            if stats.calls_decrypted != before {
                // Drop now-pure dead expression statements (e.g. orphaned `[decrypt(...), ...]`
                // array literals left behind when a dead `PutStatic` was already stripped).
                for b in &mut ir.blocks {
                    b.stmts.retain(
                        |s| !matches!(s, IrStmt::Expr(e) if expr_is_pure_literal_or_array(e)),
                    );
                }
            }
        }
    }

    if stats.calls_decrypted == 0 {
        return stats;
    }

    // 2b. Identify used decryptor helpers that now have zero remaining callers in live methods.
    let mut dead_helpers: HashSet<MethodKey> = used_helpers;
    loop {
        let mut live_calls: HashSet<MethodKey> = HashSet::new();
        for irs in lifted_by_class.iter() {
            for ir in irs {
                let key = (
                    ir.class_name.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                );
                if dead_helpers.contains(&key) {
                    continue;
                }
                collect_static_calls_method(ir, &mut live_calls);
            }
        }
        let before = dead_helpers.len();
        dead_helpers.retain(|k| !live_calls.contains(k));
        if dead_helpers.len() == before {
            break;
        }
    }
    stats.dead_helpers = dead_helpers;

    // 3. Collect immutable `<clinit>`-initialized `String[]` tables (`static String[] z = { ... }`)
    //    and single `String` fields (`static String z = "..."`) whose initializer used ZKM decryption.
    let mut candidate_tables: HashMap<StaticFieldKey, Vec<Option<String>>> = HashMap::new();
    let mut candidate_singles: HashMap<StaticFieldKey, Option<String>> = HashMap::new();
    let mut bad_tables: HashSet<StaticFieldKey> = HashSet::new();
    let mut bad_singles: HashSet<StaticFieldKey> = HashSet::new();

    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            if ir.method_name != "<clinit>" {
                continue;
            }
            for b in &ir.blocks {
                for s in &b.stmts {
                    let IrStmt::PutStatic { field, value } = s else {
                        continue;
                    };
                    let owner = hierarchy
                        .declaring_field_owner(field)
                        .unwrap_or(&field.owner)
                        .to_string();
                    let fk = (owner.clone(), field.name.clone(), field.descriptor.clone());
                    if !decrypted_fields.contains(&fk) {
                        continue;
                    }
                    if field.descriptor == "[Ljava/lang/String;" {
                        if owner != cf.this_class || candidate_tables.contains_key(&fk) {
                            bad_tables.insert(fk);
                            continue;
                        }
                        if let IrExpr::ArrayInit {
                            elem: ArrayElemType::Ref(rc),
                            elements,
                        } = value
                            && rc == "java/lang/String"
                            && !elements.is_empty()
                        {
                            let mut strs = Vec::with_capacity(elements.len());
                            let mut all_const = true;
                            for el in elements {
                                match el {
                                    IrExpr::StringConst(s) => strs.push(Some(s.clone())),
                                    IrExpr::Null => strs.push(None),
                                    _ => {
                                        all_const = false;
                                        break;
                                    }
                                }
                            }
                            if all_const {
                                candidate_tables.insert(fk, strs);
                            } else {
                                bad_tables.insert(fk);
                            }
                        } else {
                            bad_tables.insert(fk);
                        }
                    } else if field.descriptor == "Ljava/lang/String;" {
                        if owner != cf.this_class || candidate_singles.contains_key(&fk) {
                            bad_singles.insert(fk);
                            continue;
                        }
                        match value {
                            IrExpr::StringConst(s) => {
                                candidate_singles.insert(fk, Some(s.clone()));
                            }
                            IrExpr::Null => {
                                candidate_singles.insert(fk, None);
                            }
                            _ => {
                                bad_singles.insert(fk);
                            }
                        }
                    }
                }
            }
        }
    }

    for k in &bad_tables {
        candidate_tables.remove(k);
    }
    for k in &bad_singles {
        candidate_singles.remove(k);
    }
    if candidate_tables.is_empty() && candidate_singles.is_empty() {
        return stats;
    }

    // Disqualify any candidate table that is mutated or escapes anywhere in the program.
    fn check_expr_uses(
        e: &IrExpr,
        in_array_load_base: bool,
        cands: &HashMap<StaticFieldKey, Vec<Option<String>>>,
        hierarchy: &ClassHierarchy,
        disq: &mut HashSet<StaticFieldKey>,
    ) {
        match e {
            IrExpr::GetStatic { field, .. } => {
                if !in_array_load_base && field.descriptor == "[Ljava/lang/String;" {
                    let fk = (
                        hierarchy
                            .declaring_field_owner(field)
                            .unwrap_or(&field.owner)
                            .to_string(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    if cands.contains_key(&fk) {
                        disq.insert(fk);
                    }
                }
            }
            IrExpr::ArrayLoad { array, index, .. } => {
                check_expr_uses(array, true, cands, hierarchy, disq);
                check_expr_uses(index, false, cands, hierarchy, disq);
            }
            IrExpr::ArrayLength(a) => {
                check_expr_uses(a, true, cands, hierarchy, disq);
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                check_expr_uses(lhs, false, cands, hierarchy, disq);
                check_expr_uses(rhs, false, cands, hierarchy, disq);
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::GetField {
                receiver: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. }
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::PostIncField {
                receiver: operand, ..
            } => check_expr_uses(operand, false, cands, hierarchy, disq),
            IrExpr::Invoke { receiver, args, .. } => {
                if let Some(r) = receiver {
                    check_expr_uses(r, false, cands, hierarchy, disq);
                }
                for a in args {
                    check_expr_uses(a, false, cands, hierarchy, disq);
                }
            }
            IrExpr::NewExternal { args, .. }
            | IrExpr::NewObject { args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::StringConcat(args) => {
                for a in args {
                    check_expr_uses(a, false, cands, hierarchy, disq);
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                check_cond_uses(cond, cands, hierarchy, disq);
                check_expr_uses(then_expr, false, cands, hierarchy, disq);
                check_expr_uses(else_expr, false, cands, hierarchy, disq);
            }
            _ => {}
        }
    }

    fn check_cond_uses(
        c: &IrCondition,
        cands: &HashMap<StaticFieldKey, Vec<Option<String>>>,
        hierarchy: &ClassHierarchy,
        disq: &mut HashSet<StaticFieldKey>,
    ) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                check_expr_uses(lhs, false, cands, hierarchy, disq);
                check_expr_uses(rhs, false, cands, hierarchy, disq);
            }
            IrCondition::IsNull { expr, .. } => {
                check_expr_uses(expr, false, cands, hierarchy, disq)
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                check_cond_uses(a, cands, hierarchy, disq);
                check_cond_uses(b, cands, hierarchy, disq);
            }
        }
    }

    let mut disq: HashSet<StaticFieldKey> = HashSet::new();
    let mut disq_singles: HashSet<StaticFieldKey> = HashSet::new();
    for irs in lifted_by_class.iter() {
        for ir in irs {
            let is_clinit = ir.method_name == "<clinit>";
            for b in &ir.blocks {
                for s in &b.stmts {
                    match s {
                        IrStmt::PutStatic { field, value } => {
                            if !is_clinit
                                && (field.descriptor == "[Ljava/lang/String;"
                                    || field.descriptor == "Ljava/lang/String;")
                            {
                                let fk = (
                                    hierarchy
                                        .declaring_field_owner(field)
                                        .unwrap_or(&field.owner)
                                        .to_string(),
                                    field.name.clone(),
                                    field.descriptor.clone(),
                                );
                                // Allow shutdown null-outs (`F = null`); any other write disqualifies.
                                if candidate_tables.contains_key(&fk)
                                    && !matches!(value, IrExpr::Null)
                                {
                                    disq.insert(fk.clone());
                                }
                                if candidate_singles.contains_key(&fk)
                                    && !matches!(value, IrExpr::Null)
                                {
                                    disq_singles.insert(fk);
                                }
                            }
                            check_expr_uses(value, false, &candidate_tables, hierarchy, &mut disq);
                        }
                        IrStmt::ArrayStore {
                            array,
                            index,
                            value,
                            ..
                        } => {
                            check_expr_uses(array, false, &candidate_tables, hierarchy, &mut disq);
                            check_expr_uses(index, false, &candidate_tables, hierarchy, &mut disq);
                            check_expr_uses(value, false, &candidate_tables, hierarchy, &mut disq);
                        }
                        IrStmt::AssignLocal { value, .. }
                        | IrStmt::AssignTemp { value, .. }
                        | IrStmt::AssignStackReg { value, .. }
                        | IrStmt::Expr(value)
                        | IrStmt::MonitorEnter(value)
                        | IrStmt::MonitorExit(value) => {
                            check_expr_uses(value, false, &candidate_tables, hierarchy, &mut disq);
                        }
                        IrStmt::PutField {
                            receiver, value, ..
                        } => {
                            check_expr_uses(
                                receiver,
                                false,
                                &candidate_tables,
                                hierarchy,
                                &mut disq,
                            );
                            check_expr_uses(value, false, &candidate_tables, hierarchy, &mut disq);
                        }
                    }
                }
                match &b.terminator {
                    IrTerminator::CondBranch { cond, .. } => {
                        check_cond_uses(cond, &candidate_tables, hierarchy, &mut disq)
                    }
                    IrTerminator::Switch { expr, .. }
                    | IrTerminator::Return(Some(expr))
                    | IrTerminator::Throw(expr) => {
                        check_expr_uses(expr, false, &candidate_tables, hierarchy, &mut disq)
                    }
                    _ => {}
                }
            }
        }
    }
    for k in &disq {
        candidate_tables.remove(k);
    }
    for k in &disq_singles {
        candidate_singles.remove(k);
    }
    if candidate_tables.is_empty() && candidate_singles.is_empty() {
        return stats;
    }

    // 4. Inline every `ArrayLoad { array: GetStatic(F), index: IntConst(idx) }` for constant tables
    //    and `GetStatic(F)` for constant single-string fields.
    fn inline_table_expr(
        e: &mut IrExpr,
        tables: &HashMap<StaticFieldKey, Vec<Option<String>>>,
        singles: &HashMap<StaticFieldKey, Option<String>>,
        hierarchy: &ClassHierarchy,
        table_count: &mut usize,
        single_count: &mut usize,
    ) {
        if let IrExpr::ArrayLoad { array, index, .. } = e
            && let IrExpr::GetStatic { field, .. } = array.as_ref()
            && let IrExpr::IntConst(idx) = index.as_ref()
            && field.descriptor == "[Ljava/lang/String;"
            && let Ok(uidx) = usize::try_from(*idx)
        {
            let fk = (
                hierarchy
                    .declaring_field_owner(field)
                    .unwrap_or(&field.owner)
                    .to_string(),
                field.name.clone(),
                field.descriptor.clone(),
            );
            if let Some(elems) = tables.get(&fk)
                && let Some(val) = elems.get(uidx)
            {
                *e = match val {
                    Some(s) => IrExpr::StringConst(s.clone()),
                    None => IrExpr::Null,
                };
                *table_count += 1;
                return;
            }
        }
        if let IrExpr::GetStatic { field, .. } = e
            && field.descriptor == "Ljava/lang/String;"
        {
            let fk = (
                hierarchy
                    .declaring_field_owner(field)
                    .unwrap_or(&field.owner)
                    .to_string(),
                field.name.clone(),
                field.descriptor.clone(),
            );
            if let Some(val) = singles.get(&fk) {
                *e = match val {
                    Some(s) => IrExpr::StringConst(s.clone()),
                    None => IrExpr::Null,
                };
                *single_count += 1;
                return;
            }
        }
        match e {
            IrExpr::BinOp { lhs, rhs, .. } => {
                inline_table_expr(lhs, tables, singles, hierarchy, table_count, single_count);
                inline_table_expr(rhs, tables, singles, hierarchy, table_count, single_count);
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::GetField {
                receiver: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. }
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::PostIncField {
                receiver: operand, ..
            } => inline_table_expr(
                operand,
                tables,
                singles,
                hierarchy,
                table_count,
                single_count,
            ),
            IrExpr::ArrayLoad { array, index, .. } => {
                inline_table_expr(array, tables, singles, hierarchy, table_count, single_count);
                inline_table_expr(index, tables, singles, hierarchy, table_count, single_count);
            }
            IrExpr::Invoke { receiver, args, .. } => {
                if let Some(r) = receiver {
                    inline_table_expr(r, tables, singles, hierarchy, table_count, single_count);
                }
                for a in args {
                    inline_table_expr(a, tables, singles, hierarchy, table_count, single_count);
                }
            }
            IrExpr::NewExternal { args, .. }
            | IrExpr::NewObject { args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::StringConcat(args) => {
                for a in args {
                    inline_table_expr(a, tables, singles, hierarchy, table_count, single_count);
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                inline_table_cond(cond, tables, singles, hierarchy, table_count, single_count);
                inline_table_expr(
                    then_expr,
                    tables,
                    singles,
                    hierarchy,
                    table_count,
                    single_count,
                );
                inline_table_expr(
                    else_expr,
                    tables,
                    singles,
                    hierarchy,
                    table_count,
                    single_count,
                );
            }
            _ => {}
        }
    }

    fn inline_table_cond(
        c: &mut IrCondition,
        tables: &HashMap<StaticFieldKey, Vec<Option<String>>>,
        singles: &HashMap<StaticFieldKey, Option<String>>,
        hierarchy: &ClassHierarchy,
        table_count: &mut usize,
        single_count: &mut usize,
    ) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                inline_table_expr(lhs, tables, singles, hierarchy, table_count, single_count);
                inline_table_expr(rhs, tables, singles, hierarchy, table_count, single_count);
            }
            IrCondition::IsNull { expr, .. } => {
                inline_table_expr(expr, tables, singles, hierarchy, table_count, single_count)
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                inline_table_cond(a, tables, singles, hierarchy, table_count, single_count);
                inline_table_cond(b, tables, singles, hierarchy, table_count, single_count);
            }
        }
    }

    for irs in lifted_by_class.iter_mut() {
        for ir in irs.iter_mut() {
            for b in &mut ir.blocks {
                for s in &mut b.stmts {
                    match s {
                        IrStmt::AssignLocal { value, .. }
                        | IrStmt::AssignTemp { value, .. }
                        | IrStmt::AssignStackReg { value, .. }
                        | IrStmt::PutStatic { value, .. }
                        | IrStmt::Expr(value)
                        | IrStmt::MonitorEnter(value)
                        | IrStmt::MonitorExit(value) => inline_table_expr(
                            value,
                            &candidate_tables,
                            &candidate_singles,
                            hierarchy,
                            &mut stats.table_loads_inlined,
                            &mut stats.single_loads_inlined,
                        ),
                        IrStmt::PutField {
                            receiver, value, ..
                        } => {
                            inline_table_expr(
                                receiver,
                                &candidate_tables,
                                &candidate_singles,
                                hierarchy,
                                &mut stats.table_loads_inlined,
                                &mut stats.single_loads_inlined,
                            );
                            inline_table_expr(
                                value,
                                &candidate_tables,
                                &candidate_singles,
                                hierarchy,
                                &mut stats.table_loads_inlined,
                                &mut stats.single_loads_inlined,
                            );
                        }
                        IrStmt::ArrayStore {
                            array,
                            index,
                            value,
                            ..
                        } => {
                            inline_table_expr(
                                array,
                                &candidate_tables,
                                &candidate_singles,
                                hierarchy,
                                &mut stats.table_loads_inlined,
                                &mut stats.single_loads_inlined,
                            );
                            inline_table_expr(
                                index,
                                &candidate_tables,
                                &candidate_singles,
                                hierarchy,
                                &mut stats.table_loads_inlined,
                                &mut stats.single_loads_inlined,
                            );
                            inline_table_expr(
                                value,
                                &candidate_tables,
                                &candidate_singles,
                                hierarchy,
                                &mut stats.table_loads_inlined,
                                &mut stats.single_loads_inlined,
                            );
                        }
                    }
                }
                match &mut b.terminator {
                    IrTerminator::CondBranch { cond, .. } => inline_table_cond(
                        cond,
                        &candidate_tables,
                        &candidate_singles,
                        hierarchy,
                        &mut stats.table_loads_inlined,
                        &mut stats.single_loads_inlined,
                    ),
                    IrTerminator::Switch { expr, .. }
                    | IrTerminator::Return(Some(expr))
                    | IrTerminator::Throw(expr) => inline_table_expr(
                        expr,
                        &candidate_tables,
                        &candidate_singles,
                        hierarchy,
                        &mut stats.table_loads_inlined,
                        &mut stats.single_loads_inlined,
                    ),
                    _ => {}
                }
            }
        }
    }

    stats
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use lazarus_classfile::{
        AccessFlags, ConstantPool, FieldInfo, MemberRef, MethodInfo, ReturnType,
    };

    use super::*;
    use crate::types::{IrParam, IrType, TypeBucket};

    fn make_class(name: &str, fields: Vec<FieldInfo>, methods: Vec<MethodInfo>) -> ClassFile {
        ClassFile {
            minor_version: 0,
            major_version: 49,
            constant_pool: ConstantPool { entries: vec![] },
            access_flags: AccessFlags(AccessFlags::PUBLIC),
            this_class: name.into(),
            super_class: Some("java/lang/Object".into()),
            interfaces: vec![],
            fields,
            methods,
            source_file: None,
            signature: None,
            inner_classes: vec![],
        }
    }

    fn make_zkm_helpers(cls: &str, xor_key: i32) -> Vec<IrMethod> {
        // z(String): char[] { char[] a = s.toCharArray(); if (a.length < 2) a[0] ^= xor_key; return a; }
        let p0 = LocalVar {
            slot: 0,
            bucket: TypeBucket::Ref,
        };
        let arr = LocalVar {
            slot: 1,
            bucket: TypeBucket::Ref,
        };
        let idx = LocalVar {
            slot: 2,
            bucket: TypeBucket::Int,
        };
        let str_to_chars = IrMethod {
            class_name: cls.into(),
            method_name: "z".into(),
            descriptor: "(Ljava/lang/String;)[C".into(),
            is_static: true,
            params: vec![IrParam {
                slot: 0,
                ir_type: IrType::Ref("java/lang/String".into()),
                field_type: lazarus_classfile::FieldType::Object("java/lang/String".into()),
            }],
            return_type: ReturnType::Type(lazarus_classfile::FieldType::Array(Box::new(
                lazarus_classfile::FieldType::Base(lazarus_classfile::BaseType::Char),
            ))),
            blocks: vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts: vec![IrStmt::AssignLocal {
                    dst: arr,
                    value: IrExpr::Invoke {
                        kind: InvokeKind::Virtual,
                        method: MemberRef {
                            owner: "java/lang/String".into(),
                            name: "toCharArray".into(),
                            descriptor: "()[C".into(),
                            is_interface: false,
                        },
                        receiver: Some(Box::new(IrExpr::Local(
                            p0,
                            IrType::Ref("java/lang/String".into()),
                        ))),
                        args: vec![],
                        ret_ty: IrType::Array(Box::new(ArrayElemType::Char)),
                    },
                }],
                terminator: IrTerminator::Return(Some(IrExpr::Local(
                    arr,
                    IrType::Array(Box::new(ArrayElemType::Char)),
                ))),
                exception_edges: vec![],
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        };
        // z(char[]): String { for (int i = 0; i < a.length; i++) a[i] ^= xor_key; return new String(a).intern(); }
        let chars_to_str = IrMethod {
            class_name: cls.into(),
            method_name: "z".into(),
            descriptor: "([C)Ljava/lang/String;".into(),
            is_static: true,
            params: vec![IrParam {
                slot: 0,
                ir_type: IrType::Array(Box::new(ArrayElemType::Char)),
                field_type: lazarus_classfile::FieldType::Array(Box::new(
                    lazarus_classfile::FieldType::Base(lazarus_classfile::BaseType::Char),
                )),
            }],
            return_type: ReturnType::Type(lazarus_classfile::FieldType::Object(
                "java/lang/String".into(),
            )),
            blocks: vec![
                IrBlock {
                    id: 0,
                    start_pc: 0,
                    stmts: vec![IrStmt::AssignLocal {
                        dst: idx,
                        value: IrExpr::IntConst(0),
                    }],
                    terminator: IrTerminator::Goto(1),
                    exception_edges: vec![],
                    is_handler_entry: false,
                    handler_catch_type: None,
                },
                IrBlock {
                    id: 1,
                    start_pc: 1,
                    stmts: vec![],
                    terminator: IrTerminator::CondBranch {
                        cond: IrCondition::IntCmp {
                            op: CmpOp::Lt,
                            lhs: IrExpr::Local(idx, IrType::Int),
                            rhs: IrExpr::ArrayLength(Box::new(IrExpr::Local(
                                p0,
                                IrType::Array(Box::new(ArrayElemType::Char)),
                            ))),
                        },
                        true_target: 2,
                        false_target: 3,
                    },
                    exception_edges: vec![],
                    is_handler_entry: false,
                    handler_catch_type: None,
                },
                IrBlock {
                    id: 2,
                    start_pc: 2,
                    stmts: vec![
                        IrStmt::ArrayStore {
                            elem: ArrayElemType::Char,
                            array: IrExpr::Local(p0, IrType::Array(Box::new(ArrayElemType::Char))),
                            index: IrExpr::Local(idx, IrType::Int),
                            value: IrExpr::UnOp {
                                op: UnOp::I2C,
                                operand: Box::new(IrExpr::BinOp {
                                    op: BinOp::IXor,
                                    lhs: Box::new(IrExpr::ArrayLoad {
                                        elem: ArrayElemType::Char,
                                        array: Box::new(IrExpr::Local(
                                            p0,
                                            IrType::Array(Box::new(ArrayElemType::Char)),
                                        )),
                                        index: Box::new(IrExpr::Local(idx, IrType::Int)),
                                    }),
                                    rhs: Box::new(IrExpr::IntConst(xor_key)),
                                    ty: IrType::Int,
                                }),
                                ty: IrType::Int,
                            },
                        },
                        IrStmt::AssignLocal {
                            dst: idx,
                            value: IrExpr::BinOp {
                                op: BinOp::IAdd,
                                lhs: Box::new(IrExpr::Local(idx, IrType::Int)),
                                rhs: Box::new(IrExpr::IntConst(1)),
                                ty: IrType::Int,
                            },
                        },
                    ],
                    terminator: IrTerminator::Goto(1),
                    exception_edges: vec![],
                    is_handler_entry: false,
                    handler_catch_type: None,
                },
                IrBlock {
                    id: 3,
                    start_pc: 3,
                    stmts: vec![],
                    terminator: IrTerminator::Return(Some(IrExpr::Invoke {
                        kind: InvokeKind::Virtual,
                        method: MemberRef {
                            owner: "java/lang/String".into(),
                            name: "intern".into(),
                            descriptor: "()Ljava/lang/String;".into(),
                            is_interface: false,
                        },
                        receiver: Some(Box::new(IrExpr::NewExternal {
                            class: "java/lang/String".into(),
                            ctor_desc: "([C)V".into(),
                            args: vec![IrExpr::Local(
                                p0,
                                IrType::Array(Box::new(ArrayElemType::Char)),
                            )],
                        })),
                        args: vec![],
                        ret_ty: IrType::Ref("java/lang/String".into()),
                    })),
                    exception_edges: vec![],
                    is_handler_entry: false,
                    handler_catch_type: None,
                },
            ],
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        };
        vec![str_to_chars, chars_to_str]
    }

    #[test]
    fn decrypts_zkm_calls_inlines_string_table_and_drops_dead_helpers() {
        let key = 0x15;
        let encode = |s: &str| -> String {
            s.chars()
                .map(|c| char::from_u32((c as u32) ^ (key as u32)).unwrap())
                .collect()
        };
        let call_decrypt = |enc: String| IrExpr::Invoke {
            kind: InvokeKind::Static,
            method: MemberRef {
                owner: "A".into(),
                name: "z".into(),
                descriptor: "([C)Ljava/lang/String;".into(),
                is_interface: false,
            },
            receiver: None,
            args: vec![IrExpr::Invoke {
                kind: InvokeKind::Static,
                method: MemberRef {
                    owner: "A".into(),
                    name: "z".into(),
                    descriptor: "(Ljava/lang/String;)[C".into(),
                    is_interface: false,
                },
                receiver: None,
                args: vec![IrExpr::StringConst(enc)],
                ret_ty: IrType::Array(Box::new(ArrayElemType::Char)),
            }],
            ret_ty: IrType::Ref("java/lang/String".into()),
        };

        let table_ref = MemberRef {
            owner: "A".into(),
            name: "z".into(),
            descriptor: "[Ljava/lang/String;".into(),
            is_interface: false,
        };
        let clinit = IrMethod {
            class_name: "A".into(),
            method_name: "<clinit>".into(),
            descriptor: "()V".into(),
            is_static: true,
            params: vec![],
            return_type: ReturnType::Void,
            blocks: vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts: vec![IrStmt::PutStatic {
                    field: table_ref.clone(),
                    value: IrExpr::ArrayInit {
                        elem: ArrayElemType::Ref("java/lang/String".into()),
                        elements: vec![
                            call_decrypt(encode("Login")),
                            call_decrypt(encode("Loading")),
                        ],
                    },
                }],
                terminator: IrTerminator::Return(None),
                exception_edges: vec![],
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        };
        let reader = IrMethod {
            class_name: "A".into(),
            method_name: "getLabel".into(),
            descriptor: "()Ljava/lang/String;".into(),
            is_static: true,
            params: vec![],
            return_type: ReturnType::Type(lazarus_classfile::FieldType::Object(
                "java/lang/String".into(),
            )),
            blocks: vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts: vec![],
                terminator: IrTerminator::Return(Some(IrExpr::ArrayLoad {
                    elem: ArrayElemType::Ref("java/lang/String".into()),
                    array: Box::new(IrExpr::GetStatic {
                        field: table_ref,
                        ty: IrType::Array(Box::new(ArrayElemType::Ref("java/lang/String".into()))),
                    }),
                    index: Box::new(IrExpr::IntConst(1)),
                })),
                exception_edges: vec![],
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        };

        let mut methods = make_zkm_helpers("A", key);
        methods.push(clinit);
        methods.push(reader);

        let cf = make_class(
            "A",
            vec![FieldInfo {
                access_flags: AccessFlags(AccessFlags::PRIVATE | AccessFlags::STATIC),
                name: "z".into(),
                descriptor: "[Ljava/lang/String;".into(),
                constant_value: None,
                signature: None,
            }],
            vec![],
        );
        let classes = vec![cf];
        let hierarchy = ClassHierarchy::from_classes(&classes);
        let mut lifted = vec![methods];

        let stats = decode_zkm_strings(&classes, &mut lifted, &hierarchy);
        assert_eq!(stats.calls_decrypted, 2);
        assert_eq!(stats.table_loads_inlined, 1);
        assert_eq!(stats.dead_helpers.len(), 2);
        assert!(matches!(
            &lifted[0][3].blocks[0].terminator,
            IrTerminator::Return(Some(IrExpr::StringConst(s))) if s == "Loading"
        ));
    }
}
