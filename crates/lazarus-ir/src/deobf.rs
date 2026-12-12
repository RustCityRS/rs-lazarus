//! Semantics-preserving RS2 deobfuscation and IR simplification passes.
//!
//! Inspired by OpenRS2 / LostCityRS Deobfuscator transformers:
//! 1. **ExceptionTracing removal**: strips Jagex's synthetic `catch (RuntimeException)` error-reporting
//!    wrappers (`signlink.reporterror("12345, " + ...)` / `WrappedException.wrap(...)`).
//! 2. **ZKM flow-obfuscation elimination**: whole-program fixed-point proof for self-guarded zero
//!    static `boolean`/`int` flow flags (e.g. `dc.O`, `kb.C`, `u.c`), turning irreducible ZKM
//!    2-entry loops back into standard reducible `while`/`for` loops.
//! 3. **CFG simplification**: empty-goto forwarding, trivial branch folding, unreachable-block
//!    pruning, and linear basic-block merging.
//! 4. **Expression inlining & `StringBuffer`/`StringBuilder` collapsing**: eliminates single-use
//!    `$tN` temporaries while preserving evaluation order and collapses `new StringBuffer(...).append(...).toString()`
//!    chains into native `StringConcat`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use lazarus_classfile::{ClassFile, ConstantValue};

use crate::types::{
    ClassHierarchy, CmpOp, InvokeKind, IrBlock, IrCondition, IrExpr, IrMethod, IrStmt,
    IrTerminator, IrType, LocalVar, StackReg,
};

mod comparisons;
mod dead_stores;
mod discarded_reads;
mod field_multipliers;
mod host_check;
mod ref_webs;

pub use host_check::accept_any_host;

pub use field_multipliers::{
    FieldEncoding, decode_field_multipliers, decode_field_multipliers_after,
    decode_field_multipliers_with_encodings,
};

pub type StaticFieldKey = (String, String, String);
pub type MethodKey = (String, String, String);
/// Integer abstract domain tracking either an exact finite set of possible `i32` values
/// (up to 256 distinct values: a dummy `byte` argument may take any of them across call sites,
/// e.g. `{-128, ..., -107, -11, ..., 127}`, where the interval would include values none passes)
/// or a fallback inclusive interval `[lo, hi]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IntDomain {
    Values(BTreeSet<i32>),
    Range(i32, i32),
}

impl IntDomain {
    const MAX_EXACT_VALUES: usize = 256;

    pub fn singleton(v: i32) -> Self {
        let mut s = BTreeSet::new();
        s.insert(v);
        Self::Values(s)
    }

    pub fn from_set(set: BTreeSet<i32>) -> Option<Self> {
        if set.is_empty() {
            return None;
        }
        if set.len() <= Self::MAX_EXACT_VALUES {
            Some(Self::Values(set))
        } else {
            let lo = *set.first().unwrap();
            let hi = *set.last().unwrap();
            Some(Self::Range(lo, hi))
        }
    }

    pub fn as_singleton(&self) -> Option<i32> {
        match self {
            Self::Values(s) if s.len() == 1 => s.first().copied(),
            Self::Range(lo, hi) if lo == hi => Some(*lo),
            _ => None,
        }
    }

    pub fn bounds(&self) -> (i32, i32) {
        match self {
            Self::Values(s) => (*s.first().unwrap(), *s.last().unwrap()),
            Self::Range(lo, hi) => (*lo, *hi),
        }
    }

    pub fn excludes_zero(&self) -> bool {
        match self {
            Self::Values(s) => !s.contains(&0),
            Self::Range(lo, hi) => *lo > 0 || *hi < 0,
        }
    }

    pub fn union(&self, other: &Self) -> Self {
        match (self, other) {
            (Self::Values(a), Self::Values(b)) => {
                let mut merged = a.clone();
                merged.extend(b.iter().copied());
                if merged.len() <= Self::MAX_EXACT_VALUES {
                    Self::Values(merged)
                } else {
                    Self::Range(*merged.first().unwrap(), *merged.last().unwrap())
                }
            }
            _ => {
                let (a_lo, a_hi) = self.bounds();
                let (b_lo, b_hi) = other.bounds();
                Self::Range(a_lo.min(b_lo), a_hi.max(b_hi))
            }
        }
    }
}

/// Maps `(owner, method_name, descriptor)` -> `(param_index -> IntDomain)`
/// for closed internal methods whose integer arguments at every call site are statically bounded.
pub type ParamRangeMap = HashMap<MethodKey, BTreeMap<usize, IntDomain>>;

/// Whole-program non-null parameter, return, and field inference for closed internal methods & fields.
#[derive(Debug, Default, Clone)]
pub struct NonNullSigs {
    pub non_null_params: HashMap<MethodKey, BTreeSet<usize>>,
    pub non_null_returns: HashSet<MethodKey>,
    pub non_null_fields: HashSet<StaticFieldKey>,
    pub hoisted_field_inits: HashMap<StaticFieldKey, IrExpr>,
}

/// Whole-program fixed-point analysis that identifies ZKM / Jagex flow-obfuscation static
/// `boolean` / `int` fields that are provably `0` / `false` at every reachable program point.
///
/// ZKM emits patterns like:
/// ```java
/// static int u.c; // default 0
/// static boolean dc.O; // default false
/// ...
/// if (u.c != 0) { dc.O = !dc.O; }
/// ```
/// Because every non-zero write is guarded by a condition that requires one of these flags to
/// already be non-zero, none of them can ever become non-zero at runtime.
pub fn find_zkm_flow_flags(
    classes: &[ClassFile],
    methods: &[IrMethod],
) -> BTreeSet<StaticFieldKey> {
    // 1. Collect candidate static boolean/int fields without non-zero ConstantValue
    let mut candidates: BTreeSet<StaticFieldKey> = BTreeSet::new();
    let mut read_fields: BTreeSet<StaticFieldKey> = BTreeSet::new();

    for cf in classes {
        // Never touch `sign/signlink` or any class whose static fields may be written by the host
        if cf.this_class == "sign/signlink" {
            continue;
        }
        for f in &cf.fields {
            if !f.access_flags.is_static() {
                continue;
            }
            if f.descriptor != "Z" && f.descriptor != "I" {
                continue;
            }
            if let Some(ConstantValue::Integer(v)) = f.constant_value
                && v != 0
            {
                continue;
            }
            candidates.insert((cf.this_class.clone(), f.name.clone(), f.descriptor.clone()));
        }
    }

    // Track which candidate fields are actually read at least once
    for m in methods {
        for b in &m.blocks {
            for s in &b.stmts {
                collect_getstatic_stmt(s, &mut read_fields);
            }
            collect_getstatic_term(&b.terminator, &mut read_fields);
        }
    }
    candidates.retain(|k| read_fields.contains(k));

    // 2. Fixed-point: assume all fields in `candidates` are 0; remove any field that has a
    //    reachable `PutStatic` writing a non-zero (or non-constant-0) value.
    loop {
        let mut live_written: BTreeSet<StaticFieldKey> = BTreeSet::new();

        for m in methods {
            let zero_locals = find_constant_zero_locals(m, &candidates);
            let reachable = reachable_blocks_assuming_zero(m, &candidates, &zero_locals);

            for b in &m.blocks {
                if !reachable.contains(&b.id) {
                    continue;
                }
                for s in &b.stmts {
                    if let IrStmt::PutStatic { field, value } = s {
                        let key = (
                            field.owner.clone(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        );
                        if candidates.contains(&key)
                            && eval_const_int(value, &candidates, &zero_locals) != Some(0)
                        {
                            live_written.insert(key);
                        }
                    }
                }
            }
        }

        if live_written.is_empty() {
            break;
        }
        for k in live_written {
            candidates.remove(&k);
        }
    }

    candidates
}

fn collect_getstatic_expr(e: &IrExpr, out: &mut BTreeSet<StaticFieldKey>) {
    match e {
        IrExpr::GetStatic { field, .. } => {
            out.insert((
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ));
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_getstatic_expr(lhs, out);
            collect_getstatic_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            collect_getstatic_expr(operand, out);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_getstatic_expr(array, out);
            collect_getstatic_expr(index, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_getstatic_expr(r, out);
            }
            for a in args {
                collect_getstatic_expr(a, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_getstatic_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_getstatic_cond(cond, out);
            collect_getstatic_expr(then_expr, out);
            collect_getstatic_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_getstatic_stmt(s: &IrStmt, out: &mut BTreeSet<StaticFieldKey>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_getstatic_expr(value, out),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_getstatic_expr(array, out);
            collect_getstatic_expr(index, out);
            collect_getstatic_expr(value, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_getstatic_expr(receiver, out);
            collect_getstatic_expr(value, out);
        }
    }
}

fn collect_getstatic_cond(cond: &IrCondition, out: &mut BTreeSet<StaticFieldKey>) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_getstatic_expr(lhs, out);
            collect_getstatic_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_getstatic_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_getstatic_cond(a, out);
            collect_getstatic_cond(b, out);
        }
    }
}

fn collect_getstatic_term(t: &IrTerminator, out: &mut BTreeSet<StaticFieldKey>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_getstatic_cond(cond, out),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_getstatic_expr(expr, out),
        _ => {}
    }
}

/// Finds non-parameter local variables that are assigned a constant `0` (or a candidate flow flag)
/// and provably never hold a non-zero value on any reachable path. The flag's copy need not be in
/// the entry block (706's `fk.a` loads `client.jb` after an `ifnull` diamond): bytecode reads a
/// local only after assigning it, so once every reachable assignment is 0, so is every read.
///
/// Uses a fixed-point over reachable blocks (just like `find_zkm_flow_flags`) so ZKM's
/// self-guarded local flow flags (`int flag = 0; ... if (flag != 0) { flag++; }`) are also proven 0.
fn find_constant_zero_locals(
    method: &IrMethod,
    zero_fields: &BTreeSet<StaticFieldKey>,
) -> HashSet<LocalVar> {
    let mut param_vars: HashSet<LocalVar> = HashSet::new();
    for p in &method.params {
        param_vars.insert(LocalVar {
            slot: p.slot,
            bucket: p.ir_type.bucket(),
        });
    }

    // Locals an increment expression writes: step 2 sees only `AssignLocal`s.
    let mut incremented: HashSet<LocalVar> = HashSet::new();
    for b in &method.blocks {
        for s in &b.stmts {
            for e in crate::temps::stmt_exprs(s) {
                crate::temps::visit_exprs_pub(e, &mut |x| {
                    if let IrExpr::PostIncLocal { var, .. } = x {
                        incremented.insert(*var);
                    }
                });
            }
        }
    }

    // 1. Seed candidates: non-param locals assigned 0 (a constant, a known-zero field or another
    //    candidate) in the entry block, or a known-zero field anywhere (the flag's copy).
    let entry = method.blocks.first().map(|b| b.id);
    let mut candidates = HashSet::new();
    loop {
        let before = candidates.len();
        for b in &method.blocks {
            for s in &b.stmts {
                if let IrStmt::AssignLocal { dst, value } = s
                    && !param_vars.contains(dst)
                    && !incremented.contains(dst)
                    && (Some(b.id) == entry || matches!(value, IrExpr::GetStatic { .. }))
                    && eval_const_int(value, zero_fields, &candidates) == Some(0)
                {
                    candidates.insert(*dst);
                }
            }
        }
        if candidates.len() == before {
            break;
        }
    }
    if candidates.is_empty() {
        return candidates;
    }

    // 2. Fixed-point: assume all `candidates` are 0; remove any candidate that has a reachable
    //    non-zero assignment.
    loop {
        let reachable = reachable_blocks_assuming_zero(method, zero_fields, &candidates);
        let mut live_non_zero: Vec<LocalVar> = Vec::new();
        for b in &method.blocks {
            if !reachable.contains(&b.id) {
                continue;
            }
            for s in &b.stmts {
                if let IrStmt::AssignLocal { dst, value } = s
                    && candidates.contains(dst)
                    && eval_const_int(value, zero_fields, &candidates) != Some(0)
                {
                    live_non_zero.push(*dst);
                }
            }
        }
        if live_non_zero.is_empty() {
            break;
        }
        for lv in live_non_zero {
            candidates.remove(&lv);
        }
    }

    candidates
}

fn eval_const_int(
    e: &IrExpr,
    zero_fields: &BTreeSet<StaticFieldKey>,
    zero_locals: &HashSet<LocalVar>,
) -> Option<i32> {
    match e {
        IrExpr::IntConst(v) => Some(*v),
        IrExpr::GetStatic { field, .. } => {
            if zero_fields.contains(&(
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            )) {
                Some(0)
            } else {
                None
            }
        }
        IrExpr::Local(lv, _) if zero_locals.contains(lv) => Some(0),
        _ => None,
    }
}

fn eval_const_cond(
    cond: &IrCondition,
    zero_fields: &BTreeSet<StaticFieldKey>,
    zero_locals: &HashSet<LocalVar>,
) -> Option<bool> {
    match cond {
        IrCondition::IntCmp { op, lhs, rhs } => {
            let l = eval_const_int(lhs, zero_fields, zero_locals)?;
            let r = eval_const_int(rhs, zero_fields, zero_locals)?;
            Some(match op {
                CmpOp::Eq => l == r,
                CmpOp::Ne => l != r,
                CmpOp::Lt => l < r,
                CmpOp::Ge => l >= r,
                CmpOp::Gt => l > r,
                CmpOp::Le => l <= r,
            })
        }
        _ => None,
    }
}

fn reachable_blocks_assuming_zero(
    method: &IrMethod,
    zero_fields: &BTreeSet<StaticFieldKey>,
    zero_locals: &HashSet<LocalVar>,
) -> HashSet<u32> {
    let mut visited = HashSet::new();
    if method.blocks.is_empty() {
        return visited;
    }
    let block_map: HashMap<u32, &IrBlock> = method.blocks.iter().map(|b| (b.id, b)).collect();
    let stack = StackSources::new(method);
    let mut queue = VecDeque::new();
    queue.push_back(method.blocks[0].id);

    while let Some(id) = queue.pop_front() {
        if !visited.insert(id) {
            continue;
        }
        let Some(b) = block_map.get(&id) else {
            continue;
        };
        match &b.terminator {
            IrTerminator::CondBranch {
                cond,
                true_target,
                false_target,
            } => {
                let resolved = stack.resolve(id, cond);
                let cond = resolved.as_ref().unwrap_or(cond);
                if let Some(val) = eval_const_cond(cond, zero_fields, zero_locals) {
                    queue.push_back(if val { *true_target } else { *false_target });
                } else {
                    queue.push_back(*true_target);
                    queue.push_back(*false_target);
                }
            }
            other => {
                for s in other.successors() {
                    queue.push_back(s);
                }
            }
        }
        for edge in &b.exception_edges {
            queue.push_back(edge.handler_block);
        }
    }
    visited
}

/// Where a branch on a stack register got its value. ZKM's exception ranges can start between
/// `iload flag` and its `ifeq`, so the lifter splits the block there and carries the flag to the
/// branch in a stack register; a flag test must still see the flag.
struct StackSources<'a> {
    blocks: HashMap<u32, &'a IrBlock>,
    /// The predecessor of each block entered only along one normal edge (never a handler).
    single_pred: HashMap<u32, u32>,
}

impl<'a> StackSources<'a> {
    fn new(method: &'a IrMethod) -> Self {
        let mut preds: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut handlers = HashSet::new();
        for b in &method.blocks {
            for succ in b.terminator.successors() {
                preds.entry(succ).or_default().push(b.id);
            }
            handlers.extend(b.exception_edges.iter().map(|e| e.handler_block));
        }
        let single_pred = preds
            .into_iter()
            .filter_map(|(id, p)| match p.as_slice() {
                [one] if !handlers.contains(&id) => Some((id, *one)),
                _ => None,
            })
            .collect();
        Self {
            blocks: method.blocks.iter().map(|b| (b.id, b)).collect(),
            single_pred,
        }
    }

    /// The value `reg` holds at the end of block `id`: the block's last write to it, else the
    /// last write in the straight run of single-predecessor blocks leading to it.
    fn source(&self, mut id: u32, reg: StackReg) -> Option<&'a IrExpr> {
        let mut seen = HashSet::new();
        loop {
            if !seen.insert(id) {
                return None;
            }
            let b = self.blocks.get(&id)?;
            let last = b.stmts.iter().rev().find_map(|s| match s {
                IrStmt::AssignStackReg { reg: r, value, .. } if *r == reg => Some(value),
                _ => None,
            });
            if last.is_some() {
                return last;
            }
            id = *self.single_pred.get(&id)?;
        }
    }

    /// Block `id`'s branch `cond` with the stack registers it compares replaced by their values;
    /// `None` when it compares none that can be traced.
    fn resolve(&self, id: u32, cond: &IrCondition) -> Option<IrCondition> {
        let mut changed = false;
        let mut out = cond.clone();
        self.resolve_in(id, &mut out, &mut changed);
        changed.then_some(out)
    }

    fn resolve_in(&self, id: u32, cond: &mut IrCondition, changed: &mut bool) {
        match cond {
            IrCondition::IntCmp { lhs, rhs, .. } => {
                for e in [lhs, rhs] {
                    if let IrExpr::StackReg(reg, _) = e
                        && let Some(value) = self.source(id, *reg)
                    {
                        *e = value.clone();
                        *changed = true;
                    }
                }
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                self.resolve_in(id, a, changed);
                self.resolve_in(id, b, changed);
            }
            IrCondition::RefCmp { .. } | IrCondition::IsNull { .. } => {}
        }
    }
}

/// Runs the full semantics-preserving RS2 deobfuscation and readability cleanup pipeline on a
/// single `IrMethod`.
pub fn deobfuscate_method(
    method: &mut IrMethod,
    flow_flags: &BTreeSet<StaticFieldKey>,
    param_ranges: &ParamRangeMap,
    const_int_fields: &HashMap<StaticFieldKey, i32>,
    hierarchy: &ClassHierarchy,
) {
    if method.blocks.is_empty() {
        return;
    }

    // 1. Strip `javac` synchronized self-loop catch-all edges, shadowed/unreachable exception
    //    edges, pure no-op rethrow chains (including ZKM overlapping `athrow` daisy-chains), and
    //    Jagex's synthetic `catch (RuntimeException)` error-reporting wrappers in a fixpoint loop
    //    so removing inner ZKM rethrow handlers exposes outer trace wrappers and vice versa.
    clean_sync_self_exception_edges(method);
    for _ in 0..32 {
        let mut step = false;
        step |= strip_shadowed_exception_edges(method, hierarchy);
        step |= strip_noop_rethrow_handlers(method, hierarchy);
        step |= strip_exception_tracing(method, hierarchy);
        if !step {
            break;
        }
    }

    // 1b. Normalize integer/bitwise obfuscations (shift masks, `^ -1` comparisons, sign/negation)
    simplify_int_obfuscations(method);

    // 2. Fold proven-zero ZKM flow-obfuscation flags & constant branches
    fold_zkm_flow_flags(method, flow_flags);

    // 3. Fold Jagex dummy-parameter & constant-field opaque predicates using whole-program intervals
    fold_opaque_param_predicates(method, param_ranges, const_int_fields, hierarchy);

    // 4. Simplify CFG and re-fold any newly constant-zero locals exposed by pruning dead branches
    simplify_cfg(method);
    fold_zkm_flow_flags(method, flow_flags);
    simplify_cfg(method);

    // 5. (Monitor stripping deferred to post-async-analysis so async `synchronized` blocks keep
    //    their `monitorEnter`/`monitorExit` locks across `await` suspension points!)

    // 6. Collapse short-circuit branches, ternary diamonds, internal constructors,
    //    StringBuffer/StringBuilder chains, array literals & inline single-use temps/locals/stacks
    for _ in 0..16 {
        let mut changed = false;
        changed |= simplify_int_obfuscations(method);
        if fold_short_circuit_branches(method) {
            simplify_cfg(method);
            changed = true;
        }
        if fold_ternary_diamonds(method, hierarchy) {
            simplify_cfg(method);
            changed = true;
        }
        changed |= fold_internal_constructors(method);
        changed |= collapse_string_buffers(method);
        changed |= fold_array_initializers(method);
        changed |= inline_single_use_temps(method);
        changed |= crate::temps::eliminate_temps(method);
        changed |= simplify_int_obfuscations(method);
        if fold_opaque_param_predicates(method, param_ranges, const_int_fields, hierarchy) {
            simplify_cfg(method);
            changed = true;
        }
        changed |= fold_post_increments(method);
        changed |= inline_single_use_locals_and_stacks(method);
        changed |= collapse_string_buffers(method);
        if !changed {
            break;
        }
    }

    // 7. Re-tighten non-param ref local types after stripping catch handlers & dead branches,
    //    then split any remaining `JObject`-widened locals reused for disjoint live-range webs
    //    (using CFG reaching-definitions + union-find), prune newly-dead split locals (e.g.
    //    unused catch-handler stores), and re-tighten.
    tighten_local_types(method, hierarchy);
    split_reused_ref_locals(method, hierarchy);
    inline_single_use_locals_and_stacks(method);
    simplify_int_obfuscations(method);
    tighten_local_types(method, hierarchy);

    // 8. Final CFG-level short-circuit `&&` / `||` folding, CFG cleanup + prune unused locals
    fold_short_circuit_branches(method);
    simplify_cfg(method);
    prune_unused_assignments(method, hierarchy);
}

/// Folds single-predecessor empty short-circuit conditional blocks (`if (a) goto T else goto B;
/// B: if (b) goto T else goto F;` -> `if (a || b) goto T else goto F;`, and all 4 `&&`/`||`
/// polarities) to fixed point. Requiring `pred_count[B] == 1` ensures we never touch loop headers
/// or duplicate conditions, while cascading fixed-point pruning still folds arbitrarily nested
/// `((a || b) && (c || d))` graphs.
fn fold_short_circuit_branches(method: &mut IrMethod) -> bool {
    if method.blocks.len() < 2 {
        return false;
    }
    let entry_id = method.blocks[0].id;
    let mut any_changed = false;

    loop {
        let mut pred_count: HashMap<u32, usize> = HashMap::new();
        for b in &method.blocks {
            for s in b.terminator.successors() {
                *pred_count.entry(s).or_default() += 1;
            }
            for e in &b.exception_edges {
                *pred_count.entry(e.handler_block).or_default() += 1;
            }
        }
        let block_idx: HashMap<u32, usize> = method
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id, i))
            .collect();

        let mut changed = false;
        for i in 0..method.blocks.len() {
            let a_id = method.blocks[i].id;
            let (c1, t1, f1) = match &method.blocks[i].terminator {
                IrTerminator::CondBranch {
                    cond,
                    true_target,
                    false_target,
                } if true_target != false_target => (cond.clone(), *true_target, *false_target),
                _ => continue,
            };
            let a_ex = &method.blocks[i].exception_edges;

            // Try folding `false_target` (`||` chain) first, then `true_target` (`&&` chain).
            let mut new_term: Option<IrTerminator> = None;

            if f1 != a_id
                && f1 != entry_id
                && pred_count.get(&f1).copied().unwrap_or(0) == 1
                && let Some(&bi) = block_idx.get(&f1)
                && method.blocks[bi].stmts.is_empty()
                && &method.blocks[bi].exception_edges == a_ex
                && let IrTerminator::CondBranch {
                    cond: c2,
                    true_target: t2,
                    false_target: f2,
                } = &method.blocks[bi].terminator
                && *t2 != f1
                && *f2 != f1
            {
                if *t2 == t1 {
                    new_term = Some(IrTerminator::CondBranch {
                        cond: IrCondition::Or(Box::new(c1.clone()), Box::new(c2.clone())),
                        true_target: t1,
                        false_target: *f2,
                    });
                } else if *f2 == t1 {
                    new_term = Some(IrTerminator::CondBranch {
                        cond: IrCondition::Or(Box::new(c1.clone()), Box::new(c2.clone().invert())),
                        true_target: t1,
                        false_target: *t2,
                    });
                }
            }

            if new_term.is_none()
                && t1 != a_id
                && t1 != entry_id
                && pred_count.get(&t1).copied().unwrap_or(0) == 1
                && let Some(&bi) = block_idx.get(&t1)
                && method.blocks[bi].stmts.is_empty()
                && &method.blocks[bi].exception_edges == a_ex
                && let IrTerminator::CondBranch {
                    cond: c2,
                    true_target: t2,
                    false_target: f2,
                } = &method.blocks[bi].terminator
                && *t2 != t1
                && *f2 != t1
            {
                if *f2 == f1 {
                    new_term = Some(IrTerminator::CondBranch {
                        cond: IrCondition::And(Box::new(c1), Box::new(c2.clone())),
                        true_target: *t2,
                        false_target: f1,
                    });
                } else if *t2 == f1 {
                    new_term = Some(IrTerminator::CondBranch {
                        cond: IrCondition::And(Box::new(c1), Box::new(c2.clone().invert())),
                        true_target: *f2,
                        false_target: f1,
                    });
                }
            }

            if let Some(nt) = new_term {
                method.blocks[i].terminator = nt;
                changed = true;
                break;
            }
        }

        if !changed {
            break;
        }
        any_changed = true;
        prune_unreachable_blocks(method);
    }
    any_changed
}

/// Folds simple 3-block ternary diamonds (`if (c) { dst = v1; } else { dst = v2; }`) into a
/// single `dst = IrExpr::Ternary { cond: c, then_expr: v1, else_expr: v2, ty }; Goto(M)` so the
/// surrounding blocks merge into one basic block and cross-block constructor arguments / boolean
/// expressions collapse cleanly.
fn fold_ternary_diamonds(method: &mut IrMethod, hierarchy: &ClassHierarchy) -> bool {
    if method.blocks.len() < 3 {
        return false;
    }
    let entry_id = method.blocks[0].id;
    let mut any_changed = false;

    loop {
        let mut pred_count: HashMap<u32, usize> = HashMap::new();
        for b in &method.blocks {
            for s in b.terminator.successors() {
                *pred_count.entry(s).or_default() += 1;
            }
            for e in &b.exception_edges {
                *pred_count.entry(e.handler_block).or_default() += 1;
            }
        }
        let block_idx: HashMap<u32, usize> = method
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id, i))
            .collect();

        let mut changed = false;
        for i in 0..method.blocks.len() {
            let a_id = method.blocks[i].id;
            let (cond, t_id, f_id) = match &method.blocks[i].terminator {
                IrTerminator::CondBranch {
                    cond,
                    true_target,
                    false_target,
                } if true_target != false_target => (cond.clone(), *true_target, *false_target),
                _ => continue,
            };
            if t_id == a_id
                || f_id == a_id
                || t_id == entry_id
                || f_id == entry_id
                || pred_count.get(&t_id).copied().unwrap_or(0) != 1
                || pred_count.get(&f_id).copied().unwrap_or(0) != 1
            {
                continue;
            }
            let (Some(&ti), Some(&fi)) = (block_idx.get(&t_id), block_idx.get(&f_id)) else {
                continue;
            };
            if method.blocks[ti].is_handler_entry
                || method.blocks[fi].is_handler_entry
                || method.blocks[ti].exception_edges != method.blocks[i].exception_edges
                || method.blocks[fi].exception_edges != method.blocks[i].exception_edges
                || method.blocks[ti].stmts.len() != 1
                || method.blocks[fi].stmts.len() != 1
            {
                continue;
            }
            let (IrTerminator::Goto(tm), IrTerminator::Goto(fm)) =
                (&method.blocks[ti].terminator, &method.blocks[fi].terminator)
            else {
                continue;
            };
            if tm != fm || *tm == t_id || *tm == f_id {
                continue;
            }
            let merge_id = *tm;

            let folded_stmt = match (&method.blocks[ti].stmts[0], &method.blocks[fi].stmts[0]) {
                (
                    IrStmt::AssignStackReg {
                        reg: r1,
                        ty: ty1,
                        value: v1,
                    },
                    IrStmt::AssignStackReg {
                        reg: r2,
                        ty: ty2,
                        value: v2,
                    },
                ) if r1 == r2
                    && !matches!(v1, IrExpr::Alloc(_))
                    && !matches!(v2, IrExpr::Alloc(_)) =>
                {
                    let ty = IrType::join(ty1, ty2, hierarchy);
                    let value = if v1 == v2 && !cond_has_side_effect(&cond) {
                        v1.clone()
                    } else {
                        IrExpr::Ternary {
                            cond: Box::new(cond),
                            then_expr: Box::new(v1.clone()),
                            else_expr: Box::new(v2.clone()),
                            ty: ty.clone(),
                        }
                    };
                    Some(IrStmt::AssignStackReg {
                        reg: *r1,
                        ty,
                        value,
                    })
                }
                (
                    IrStmt::AssignLocal { dst: d1, value: v1 },
                    IrStmt::AssignLocal { dst: d2, value: v2 },
                ) if d1 == d2
                    && !expr_has_side_effect(v1)
                    && !expr_has_side_effect(v2)
                    && expr_complexity(v1) <= 6
                    && expr_complexity(v2) <= 6
                    && !matches!(v1, IrExpr::Alloc(_))
                    && !matches!(v2, IrExpr::Alloc(_)) =>
                {
                    let ty = IrType::join(&v1.ty(), &v2.ty(), hierarchy);
                    let value = if v1 == v2 && !cond_has_side_effect(&cond) {
                        v1.clone()
                    } else {
                        IrExpr::Ternary {
                            cond: Box::new(cond),
                            then_expr: Box::new(v1.clone()),
                            else_expr: Box::new(v2.clone()),
                            ty,
                        }
                    };
                    Some(IrStmt::AssignLocal { dst: *d1, value })
                }
                _ => None,
            };

            if let Some(stmt) = folded_stmt {
                method.blocks[i].stmts.push(stmt);
                method.blocks[i].terminator = IrTerminator::Goto(merge_id);
                changed = true;
                break;
            }
        }

        if !changed {
            break;
        }
        any_changed = true;
        prune_unreachable_blocks(method);
    }

    any_changed
}

/// Recomputes each non-param reference local's `IrType` as the LCA of all remaining assignments
/// to it (recovering concrete types like `class_33` or `Array<class_15>` that were widened to
/// `java/lang/Object` solely because a now-stripped `catch (RuntimeException)` reused the slot).
fn tighten_local_types(method: &mut IrMethod, hierarchy: &ClassHierarchy) {
    let param_vars: HashSet<LocalVar> = method
        .params
        .iter()
        .map(|p| LocalVar {
            slot: p.slot,
            bucket: p.ir_type.bucket(),
        })
        .collect();

    let mut merged: HashMap<LocalVar, IrType> = HashMap::new();
    for b in &method.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignLocal { dst, value } = s
                && dst.bucket == crate::types::TypeBucket::Ref
                && !param_vars.contains(dst)
            {
                let rhs_ty = value.ty();
                if matches!(rhs_ty, IrType::Null) {
                    continue;
                }
                merged
                    .entry(*dst)
                    .and_modify(|cur| {
                        *cur = merge_ref_ir_types(cur, &rhs_ty, hierarchy);
                    })
                    .or_insert(rhs_ty);
            }
        }
    }

    let mut updated = HashMap::new();
    for (lv, tight_ty) in merged {
        if let Some(slot_ty) = method.locals.get_mut(&lv)
            && is_strictly_narrower_ref(&tight_ty, slot_ty, hierarchy)
        {
            *slot_ty = tight_ty.clone();
            updated.insert(lv, tight_ty);
        }
    }
    if !updated.is_empty() {
        for b in &mut method.blocks {
            for s in &mut b.stmts {
                rewrite_stmt_exprs(s, &mut |e| {
                    if let IrExpr::Local(lv, ty) = e
                        && let Some(new_ty) = updated.get(lv)
                    {
                        *ty = new_ty.clone();
                    }
                });
            }
            rewrite_term_exprs(&mut b.terminator, &mut |e| {
                if let IrExpr::Local(lv, ty) = e
                    && let Some(new_ty) = updated.get(lv)
                {
                    *ty = new_ty.clone();
                }
            });
        }
    }
}

fn merge_ref_ir_types(a: &IrType, b: &IrType, hierarchy: &ClassHierarchy) -> IrType {
    if a == b {
        return a.clone();
    }
    match (a, b) {
        (IrType::Ref(c1), IrType::Ref(c2)) => IrType::Ref(hierarchy.lca(c1, c2)),
        _ => IrType::Ref("java/lang/Object".to_string()),
    }
}

/// Returns all closed internal methods (static, private, constructor, or virtual methods with
/// no overriding/overridden declaration in any subclass or superclass in the JAR).
fn find_closed_internal_methods(
    classes: &[ClassFile],
    hierarchy: &ClassHierarchy,
) -> HashSet<MethodKey> {
    let mut virtual_owners: HashMap<(String, String), Vec<String>> = HashMap::new();
    for cf in classes {
        for m in &cf.methods {
            if !m.access_flags.is_static() && !m.access_flags.is_private() && m.name != "<init>" {
                virtual_owners
                    .entry((m.name.clone(), m.descriptor.clone()))
                    .or_default()
                    .push(cf.this_class.clone());
            }
        }
    }

    let jdk_callbacks: HashSet<&str> = [
        "main",
        "<clinit>",
        "init",
        "start",
        "stop",
        "destroy",
        "run",
        "paint",
        "update",
        "repaint",
        "toString",
        "equals",
        "hashCode",
        "clone",
        "compareTo",
        "compare",
        "keyPressed",
        "keyReleased",
        "keyTyped",
        "mouseClicked",
        "mouseEntered",
        "mouseExited",
        "mousePressed",
        "mouseReleased",
        "mouseDragged",
        "mouseMoved",
        "mouseWheelMoved",
        "focusGained",
        "focusLost",
        // Java 1.0 event handlers (Component.handleEvent), overridden by RuneScape Classic.
        "handleEvent",
        "postEvent",
        "mouseDown",
        "mouseUp",
        "mouseDrag",
        "mouseMove",
        "mouseEnter",
        "mouseExit",
        "keyDown",
        "keyUp",
        "action",
        "gotFocus",
        "lostFocus",
        "windowActivated",
        "windowClosed",
        "windowClosing",
        "windowDeactivated",
        "windowDeiconified",
        "windowIconified",
        "windowOpened",
        "addConsumer",
        "isConsumer",
        "removeConsumer",
        "startProduction",
        "requestTopDownLeftRightResend",
        "imageUpdate",
    ]
    .into_iter()
    .collect();

    let mut closed = HashSet::new();
    for cf in classes {
        // Never assume closed callers on `sign/signlink` (boot.ts calls startpriv, etc.)
        if cf.this_class == "sign/signlink" {
            continue;
        }
        for m in &cf.methods {
            if jdk_callbacks.contains(m.name.as_str()) {
                continue;
            }
            if m.name == "<init>" && m.descriptor == "()V" {
                continue;
            }
            let is_closed = if m.access_flags.is_static()
                || m.access_flags.is_private()
                || m.name == "<init>"
            {
                true
            } else {
                // Virtual method is closed iff no OTHER class in its inheritance hierarchy
                // (subclass or superclass) also declares `(name, descriptor)`!
                let owners = virtual_owners.get(&(m.name.clone(), m.descriptor.clone()));
                owners.is_none_or(|list| {
                    list.iter().all(|other| {
                        other == &cf.this_class
                            || (!hierarchy.is_subclass(other, &cf.this_class)
                                && !hierarchy.is_subclass(&cf.this_class, other))
                    })
                })
            };
            if is_closed {
                closed.insert((cf.this_class.clone(), m.name.clone(), m.descriptor.clone()));
            }
        }
    }
    closed
}

/// Resolves a field reference `(owner, name, descriptor)` up the superclass chain to its
/// declaring internal `StaticFieldKey`, if declared by any class in `declared_fields`.
fn resolve_field_key(
    owner: &str,
    name: &str,
    descriptor: &str,
    declared_fields: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
) -> Option<StaticFieldKey> {
    let mut cur = Some(owner);
    let mut visited = 0usize;
    while let Some(cls) = cur {
        visited += 1;
        if visited > 64 {
            break;
        }
        let key = (cls.to_string(), name.to_string(), descriptor.to_string());
        if declared_fields.contains(&key) {
            return Some(key);
        }
        cur = hierarchy.superclass(cls);
    }
    None
}

/// Resolves a field reference `(owner, name, descriptor)` up the superclass chain against a
/// `HashMap<StaticFieldKey, i32>` of proven constant int fields.
fn lookup_const_int_field(
    owner: &str,
    name: &str,
    descriptor: &str,
    const_fields: &HashMap<StaticFieldKey, i32>,
    hierarchy: &ClassHierarchy,
) -> Option<i32> {
    if const_fields.is_empty() {
        return None;
    }
    let mut cur = Some(owner);
    let mut visited = 0usize;
    while let Some(cls) = cur {
        visited += 1;
        if visited > 64 {
            break;
        }
        let key = (cls.to_string(), name.to_string(), descriptor.to_string());
        if let Some(&v) = const_fields.get(&key) {
            return Some(v);
        }
        cur = hierarchy.superclass(cls);
    }
    None
}

/// Whole-program constant integer/boolean field analysis.
///
/// Finds every internal (non-`sign/signlink`) `I`/`Z`/`B`/`S`/`C` field whose value is provably a
/// single compile-time constant `k` at every reachable read site across the JAR. This lets
/// `find_param_int_ranges` and `fold_opaque_param_predicates` fold Jagex's dummy-field guards
/// (e.g., `if (dummy !== this.field924) { ... }` where `this.field924` is always `9`).
pub fn find_constant_int_fields(
    classes: &[ClassFile],
    methods: &[IrMethod],
    hierarchy: &ClassHierarchy,
) -> HashMap<StaticFieldKey, i32> {
    let mut declared_fields: HashSet<StaticFieldKey> = HashSet::new();
    let mut field_meta: HashMap<StaticFieldKey, (bool, Option<i32>)> = HashMap::new();
    for cf in classes {
        if cf.this_class == "sign/signlink" {
            continue;
        }
        for f in &cf.fields {
            if matches!(f.descriptor.as_str(), "I" | "Z" | "B" | "S" | "C") {
                let key = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
                let cv = match f.constant_value {
                    Some(ConstantValue::Integer(v)) => Some(v),
                    _ => None,
                };
                declared_fields.insert(key.clone());
                field_meta.insert(key, (f.access_flags.is_static(), cv));
            }
        }
    }

    #[derive(Clone, Copy)]
    enum WriteSummary {
        Unwritten,
        Const(i32),
        NonConst,
    }
    let mut writes: HashMap<StaticFieldKey, WriteSummary> = declared_fields
        .iter()
        .map(|k| {
            let init = match field_meta[k].1 {
                Some(v) => WriteSummary::Const(v),
                None => WriteSummary::Unwritten,
            };
            (k.clone(), init)
        })
        .collect();

    fn mark_write(
        writes: &mut HashMap<StaticFieldKey, WriteSummary>,
        key: StaticFieldKey,
        val: Option<i32>,
    ) {
        if let Some(entry) = writes.get_mut(&key) {
            *entry = match (*entry, val) {
                (WriteSummary::NonConst, _) | (_, None) => WriteSummary::NonConst,
                (WriteSummary::Unwritten, Some(v)) => WriteSummary::Const(v),
                (WriteSummary::Const(prev), Some(v)) if prev == v => WriteSummary::Const(prev),
                _ => WriteSummary::NonConst,
            };
        }
    }

    // Inspect all writes (PutStatic, PutField, PostIncStatic, PostIncField) across all methods
    let mark_postinc_expr = |e: &IrExpr, writes: &mut HashMap<StaticFieldKey, WriteSummary>| {
        fn visit(
            e: &IrExpr,
            declared: &HashSet<StaticFieldKey>,
            hierarchy: &ClassHierarchy,
            writes: &mut HashMap<StaticFieldKey, WriteSummary>,
        ) {
            match e {
                IrExpr::PostIncStatic { field, .. } => {
                    if let Some(k) = resolve_field_key(
                        &field.owner,
                        &field.name,
                        &field.descriptor,
                        declared,
                        hierarchy,
                    ) {
                        writes.insert(k, WriteSummary::NonConst);
                    }
                }
                IrExpr::PostIncField {
                    receiver, field, ..
                } => {
                    visit(receiver, declared, hierarchy, writes);
                    if let Some(k) = resolve_field_key(
                        &field.owner,
                        &field.name,
                        &field.descriptor,
                        declared,
                        hierarchy,
                    ) {
                        writes.insert(k, WriteSummary::NonConst);
                    }
                }
                IrExpr::BinOp { lhs, rhs, .. } => {
                    visit(lhs, declared, hierarchy, writes);
                    visit(rhs, declared, hierarchy, writes);
                }
                IrExpr::UnOp { operand, .. }
                | IrExpr::ArrayLength(operand)
                | IrExpr::GetField {
                    receiver: operand, ..
                }
                | IrExpr::NewArray {
                    length: operand, ..
                }
                | IrExpr::CheckCast { expr: operand, .. }
                | IrExpr::InstanceOf { expr: operand, .. } => {
                    visit(operand, declared, hierarchy, writes);
                }
                IrExpr::ArrayLoad { array, index, .. } => {
                    visit(array, declared, hierarchy, writes);
                    visit(index, declared, hierarchy, writes);
                }
                IrExpr::Invoke { receiver, args, .. } => {
                    if let Some(r) = receiver {
                        visit(r, declared, hierarchy, writes);
                    }
                    for a in args {
                        visit(a, declared, hierarchy, writes);
                    }
                }
                IrExpr::NewExternal { args, .. }
                | IrExpr::NewObject { args, .. }
                | IrExpr::MultiANewArray { dims: args, .. }
                | IrExpr::ArrayInit { elements: args, .. }
                | IrExpr::StringConcat(args) => {
                    for a in args {
                        visit(a, declared, hierarchy, writes);
                    }
                }
                IrExpr::Ternary {
                    then_expr,
                    else_expr,
                    ..
                } => {
                    visit(then_expr, declared, hierarchy, writes);
                    visit(else_expr, declared, hierarchy, writes);
                }
                _ => {}
            }
        }
        visit(e, &declared_fields, hierarchy, writes);
    };

    for m in methods {
        for b in &m.blocks {
            for s in &b.stmts {
                match s {
                    IrStmt::PutStatic { field, value } => {
                        mark_postinc_expr(value, &mut writes);
                        if let Some(k) = resolve_field_key(
                            &field.owner,
                            &field.name,
                            &field.descriptor,
                            &declared_fields,
                            hierarchy,
                        ) {
                            let val = match value {
                                IrExpr::IntConst(v) => Some(*v),
                                _ => None,
                            };
                            mark_write(&mut writes, k, val);
                        }
                    }
                    IrStmt::PutField {
                        receiver,
                        field,
                        value,
                    } => {
                        mark_postinc_expr(receiver, &mut writes);
                        mark_postinc_expr(value, &mut writes);
                        if let Some(k) = resolve_field_key(
                            &field.owner,
                            &field.name,
                            &field.descriptor,
                            &declared_fields,
                            hierarchy,
                        ) {
                            let val = match value {
                                IrExpr::IntConst(v) => Some(*v),
                                _ => None,
                            };
                            mark_write(&mut writes, k, val);
                        }
                    }
                    IrStmt::AssignLocal { value, .. }
                    | IrStmt::AssignTemp { value, .. }
                    | IrStmt::AssignStackReg { value, .. }
                    | IrStmt::Expr(value)
                    | IrStmt::MonitorEnter(value)
                    | IrStmt::MonitorExit(value) => mark_postinc_expr(value, &mut writes),
                    IrStmt::ArrayStore {
                        array,
                        index,
                        value,
                        ..
                    } => {
                        mark_postinc_expr(array, &mut writes);
                        mark_postinc_expr(index, &mut writes);
                        mark_postinc_expr(value, &mut writes);
                    }
                }
            }
            match &b.terminator {
                IrTerminator::Switch { expr, .. }
                | IrTerminator::Return(Some(expr))
                | IrTerminator::Throw(expr) => mark_postinc_expr(expr, &mut writes),
                _ => {}
            }
        }
    }

    // Check which classes have `<init>` that invokes a virtual/interface method on `this`
    // (a subclass field written after `super()` could be observed as 0 during such a call).
    let mut ctor_calls_virtual_on_this: HashSet<String> = HashSet::new();
    for m in methods {
        if m.method_name != "<init>" {
            continue;
        }
        let mut calls_virt = false;
        for b in &m.blocks {
            for s in &b.stmts {
                if stmt_calls_virtual_on_this(s) {
                    calls_virt = true;
                    break;
                }
            }
            if calls_virt {
                break;
            }
        }
        if calls_virt {
            ctor_calls_virtual_on_this.insert(m.class_name.clone());
        }
    }

    // Group `<init>` and `<clinit>` methods by class name
    let mut ctors_by_class: HashMap<&str, Vec<&IrMethod>> = HashMap::new();
    let mut clinit_by_class: HashMap<&str, &IrMethod> = HashMap::new();
    for m in methods {
        if m.method_name == "<init>" {
            ctors_by_class.entry(&m.class_name).or_default().push(m);
        } else if m.method_name == "<clinit>" {
            clinit_by_class.insert(&m.class_name, m);
        }
    }

    // Track which classes read each candidate field (for sound `<clinit>` call safety checks)
    let mut field_readers: HashMap<StaticFieldKey, HashSet<String>> = HashMap::new();
    for m in methods {
        let mut m_reads: HashSet<StaticFieldKey> = HashSet::new();
        for b in &m.blocks {
            for s in &b.stmts {
                collect_all_field_reads_stmt(s, &declared_fields, hierarchy, &mut m_reads);
            }
            collect_all_field_reads_term(&b.terminator, &declared_fields, hierarchy, &mut m_reads);
        }
        for fk in m_reads {
            field_readers
                .entry(fk)
                .or_default()
                .insert(m.class_name.clone());
        }
    }

    let mut result: HashMap<StaticFieldKey, i32> = HashMap::new();
    for (key, summary) in writes {
        let (is_static, const_val) = field_meta[&key];
        let k = match summary {
            WriteSummary::Unwritten => 0,
            WriteSummary::Const(v) => v,
            WriteSummary::NonConst => continue,
        };
        if k == 0 || const_val == Some(k) {
            result.insert(key, k);
            continue;
        }
        if is_static {
            // Must be unconditionally initialized in `<clinit>` entry block before any read or
            // any call that could observe the field prior to initialization.
            let Some(clinit) = clinit_by_class.get(key.0.as_str()) else {
                continue;
            };
            let readers = field_readers.get(&key);
            if let Some(entry) = clinit.blocks.first()
                && block_unconditionally_inits_static(entry, &key, k, readers)
            {
                result.insert(key, k);
            }
        } else {
            // Check no superclass `<init>` calls a virtual method on `this`
            let mut sup_safe = true;
            let mut cur = hierarchy.superclass(&key.0);
            let mut depth = 0usize;
            while let Some(sup) = cur {
                depth += 1;
                if depth > 64 {
                    break;
                }
                if ctor_calls_virtual_on_this.contains(sup) {
                    sup_safe = false;
                    break;
                }
                cur = hierarchy.superclass(sup);
            }
            if !sup_safe {
                continue;
            }
            let Some(ctors) = ctors_by_class.get(key.0.as_str()) else {
                continue;
            };
            if ctors.is_empty() {
                continue;
            }
            let all_ctors_init = ctors.iter().all(|ctor| {
                let Some(entry) = ctor.blocks.first() else {
                    return false;
                };
                block_unconditionally_inits_instance(entry, &key, k)
            });
            if all_ctors_init {
                result.insert(key, k);
            }
        }
    }
    result
}

fn expr_calls_virtual_on_this(e: &IrExpr) -> bool {
    match e {
        IrExpr::Invoke {
            kind,
            receiver,
            args,
            ..
        } => {
            if matches!(kind, InvokeKind::Virtual | InvokeKind::Interface)
                && matches!(receiver.as_deref(), Some(IrExpr::This(_)))
            {
                return true;
            }
            receiver.as_deref().is_some_and(expr_calls_virtual_on_this)
                || args.iter().any(expr_calls_virtual_on_this)
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            expr_calls_virtual_on_this(lhs) || expr_calls_virtual_on_this(rhs)
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_calls_virtual_on_this(operand),
        IrExpr::ArrayLoad { array, index, .. } => {
            expr_calls_virtual_on_this(array) || expr_calls_virtual_on_this(index)
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => args.iter().any(expr_calls_virtual_on_this),
        IrExpr::Ternary {
            then_expr,
            else_expr,
            ..
        } => expr_calls_virtual_on_this(then_expr) || expr_calls_virtual_on_this(else_expr),
        _ => false,
    }
}

fn stmt_calls_virtual_on_this(s: &IrStmt) -> bool {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => expr_calls_virtual_on_this(value),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            expr_calls_virtual_on_this(array)
                || expr_calls_virtual_on_this(index)
                || expr_calls_virtual_on_this(value)
        }
        IrStmt::PutField {
            receiver, value, ..
        } => expr_calls_virtual_on_this(receiver) || expr_calls_virtual_on_this(value),
    }
}

fn block_unconditionally_inits_static(
    entry: &IrBlock,
    key: &StaticFieldKey,
    val: i32,
    readers: Option<&HashSet<String>>,
) -> bool {
    let read_by_other_class = readers.is_some_and(|set| set.iter().any(|c| c != &key.0));
    for s in &entry.stmts {
        if let IrStmt::PutStatic { field, value } = s
            && field.owner == key.0
            && field.name == key.1
            && field.descriptor == key.2
            && matches!(value, IrExpr::IntConst(v) if *v == val)
        {
            return true;
        }
        if stmt_reads_field(s, key) {
            return false;
        }
        if stmt_has_invoke(s) && (read_by_other_class || stmt_invokes_class(s, &key.0)) {
            return false;
        }
    }
    false
}

fn expr_invokes_class(e: &IrExpr, cls: &str) -> bool {
    match e {
        IrExpr::Invoke {
            method,
            receiver,
            args,
            ..
        } => {
            method.owner == cls
                || receiver
                    .as_deref()
                    .is_some_and(|r| expr_invokes_class(r, cls))
                || args.iter().any(|a| expr_invokes_class(a, cls))
        }
        IrExpr::NewObject { class, args, .. } => {
            class == cls || args.iter().any(|a| expr_invokes_class(a, cls))
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            expr_invokes_class(lhs, cls) || expr_invokes_class(rhs, cls)
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_invokes_class(operand, cls),
        IrExpr::ArrayLoad { array, index, .. } => {
            expr_invokes_class(array, cls) || expr_invokes_class(index, cls)
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => args.iter().any(|a| expr_invokes_class(a, cls)),
        IrExpr::Ternary {
            then_expr,
            else_expr,
            ..
        } => expr_invokes_class(then_expr, cls) || expr_invokes_class(else_expr, cls),
        _ => false,
    }
}

fn stmt_invokes_class(s: &IrStmt, cls: &str) -> bool {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => expr_invokes_class(value, cls),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            expr_invokes_class(array, cls)
                || expr_invokes_class(index, cls)
                || expr_invokes_class(value, cls)
        }
        IrStmt::PutField {
            receiver, value, ..
        } => expr_invokes_class(receiver, cls) || expr_invokes_class(value, cls),
    }
}

fn block_unconditionally_inits_instance(entry: &IrBlock, key: &StaticFieldKey, val: i32) -> bool {
    for s in &entry.stmts {
        // Delegating `this(...)` constructor call initializes the field via the target ctor
        if let IrStmt::Expr(IrExpr::Invoke {
            kind: InvokeKind::Special,
            method,
            receiver: Some(recv),
            ..
        }) = s
            && matches!(recv.as_ref(), IrExpr::This(_))
            && method.owner == key.0
            && method.name == "<init>"
        {
            return true;
        }
        if let IrStmt::PutField {
            receiver,
            field,
            value,
        } = s
            && matches!(receiver, IrExpr::This(_))
            && field.name == key.1
            && field.descriptor == key.2
            && matches!(value, IrExpr::IntConst(v) if *v == val)
        {
            return true;
        }
        if stmt_reads_field(s, key) {
            return false;
        }
    }
    false
}

fn expr_reads_field(e: &IrExpr, key: &StaticFieldKey) -> bool {
    match e {
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            field.owner == key.0 && field.name == key.1 && field.descriptor == key.2
        }
        IrExpr::GetField {
            receiver, field, ..
        }
        | IrExpr::PostIncField {
            receiver, field, ..
        } => (field.name == key.1 && field.descriptor == key.2) || expr_reads_field(receiver, key),
        IrExpr::BinOp { lhs, rhs, .. } => expr_reads_field(lhs, key) || expr_reads_field(rhs, key),
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_reads_field(operand, key),
        IrExpr::ArrayLoad { array, index, .. } => {
            expr_reads_field(array, key) || expr_reads_field(index, key)
        }
        IrExpr::Invoke { receiver, args, .. } => {
            receiver
                .as_deref()
                .is_some_and(|r| expr_reads_field(r, key))
                || args.iter().any(|a| expr_reads_field(a, key))
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => args.iter().any(|a| expr_reads_field(a, key)),
        IrExpr::Ternary {
            then_expr,
            else_expr,
            ..
        } => expr_reads_field(then_expr, key) || expr_reads_field(else_expr, key),
        _ => false,
    }
}

fn stmt_reads_field(s: &IrStmt, key: &StaticFieldKey) -> bool {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => expr_reads_field(value, key),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            expr_reads_field(array, key)
                || expr_reads_field(index, key)
                || expr_reads_field(value, key)
        }
        IrStmt::PutField {
            receiver, value, ..
        } => expr_reads_field(receiver, key) || expr_reads_field(value, key),
    }
}

fn expr_has_invoke(e: &IrExpr) -> bool {
    match e {
        IrExpr::Invoke { .. } | IrExpr::NewExternal { .. } | IrExpr::NewObject { .. } => true,
        IrExpr::BinOp { lhs, rhs, .. } => expr_has_invoke(lhs) || expr_has_invoke(rhs),
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_has_invoke(operand),
        IrExpr::ArrayLoad { array, index, .. } => expr_has_invoke(array) || expr_has_invoke(index),
        IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => args.iter().any(expr_has_invoke),
        IrExpr::Ternary {
            then_expr,
            else_expr,
            ..
        } => expr_has_invoke(then_expr) || expr_has_invoke(else_expr),
        _ => false,
    }
}

fn stmt_has_invoke(s: &IrStmt) -> bool {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => expr_has_invoke(value),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => expr_has_invoke(array) || expr_has_invoke(index) || expr_has_invoke(value),
        IrStmt::PutField {
            receiver, value, ..
        } => expr_has_invoke(receiver) || expr_has_invoke(value),
    }
}

/// Groups every closed internal method (including closed internal virtual-override families) into
/// canonical family IDs so whole-program analyses (`find_param_int_ranges`, `find_unused_dummy_params`)
/// handle both non-overridden methods AND polymorphic internal override hierarchies like
/// `ModelSource.getTempModel` -> `ClientProj` / `ClientPlayer` / `ClientNpc` / `ClientObj`.
struct ClosedMethodFamilies {
    /// Maps any declared OR inherited internal call target `(owner, name, desc)` to its family ID.
    target_to_family: HashMap<MethodKey, usize>,
    /// For each family ID, all declared `MethodKey`s belonging to that family.
    family_members: Vec<Vec<MethodKey>>,
}

fn jdk_callback_names() -> HashSet<&'static str> {
    [
        "main",
        "<clinit>",
        "init",
        "start",
        "stop",
        "destroy",
        "run",
        "paint",
        "update",
        "repaint",
        "toString",
        "equals",
        "hashCode",
        "clone",
        "finalize",
        "compareTo",
        "compare",
        "keyPressed",
        "keyReleased",
        "keyTyped",
        "mouseClicked",
        "mouseEntered",
        "mouseExited",
        "mousePressed",
        "mouseReleased",
        "mouseDragged",
        "mouseMoved",
        "mouseWheelMoved",
        "focusGained",
        "focusLost",
        // Java 1.0 event handlers (Component.handleEvent), overridden by RuneScape Classic.
        "handleEvent",
        "postEvent",
        "mouseDown",
        "mouseUp",
        "mouseDrag",
        "mouseMove",
        "mouseEnter",
        "mouseExit",
        "keyDown",
        "keyUp",
        "action",
        "gotFocus",
        "lostFocus",
        "windowActivated",
        "windowClosed",
        "windowClosing",
        "windowDeactivated",
        "windowDeiconified",
        "windowIconified",
        "windowOpened",
        "addConsumer",
        "isConsumer",
        "removeConsumer",
        "startProduction",
        "requestTopDownLeftRightResend",
        "imageUpdate",
        "getGraphics",
        "getCodeBase",
        "getDocumentBase",
        "getParameter",
        "getImage",
        "getAudioClip",
        "showStatus",
        "createImage",
        "getSize",
        "getBounds",
        "getInsets",
        "setTitle",
        "setResizable",
        "show",
        "toFront",
        "resize",
        "processEvent",
        "read",
        "write",
        "close",
        "flush",
        "available",
        "skip",
        "mark",
        "reset",
        "markSupported",
        "getInputStream",
        "getOutputStream",
        "connect",
    ]
    .into_iter()
    .collect()
}

fn build_closed_method_families(
    classes: &[ClassFile],
    methods: &[IrMethod],
    hierarchy: &ClassHierarchy,
) -> ClosedMethodFamilies {
    let jdk_callbacks = jdk_callback_names();
    let internal_classes: HashSet<&str> = classes.iter().map(|c| c.this_class.as_str()).collect();

    // Build transitive ancestor set (superclasses + interfaces) for every internal class
    let iface_map: HashMap<&str, &[String]> = classes
        .iter()
        .map(|c| (c.this_class.as_str(), c.interfaces.as_slice()))
        .collect();
    let mut ancestors_of: HashMap<&str, HashSet<String>> = HashMap::new();
    for cf in classes {
        let mut ancs = HashSet::new();
        let mut stack: Vec<String> = vec![cf.this_class.clone()];
        while let Some(cur) = stack.pop() {
            if !ancs.insert(cur.clone()) {
                continue;
            }
            if let Some(sup) = hierarchy.superclass(&cur) {
                stack.push(sup.to_string());
            }
            if let Some(ifaces) = iface_map.get(cur.as_str()) {
                for iface in *ifaces {
                    stack.push(iface.clone());
                }
            }
        }
        ancestors_of.insert(cf.this_class.as_str(), ancs);
    }
    let is_subtype = |sub: &str, sup: &str| -> bool {
        if sub == sup {
            return true;
        }
        if let Some(ancs) = ancestors_of.get(sub) {
            ancs.contains(sup)
        } else {
            hierarchy.is_subclass(sub, sup)
        }
    };

    // Collect any external call targets `(ext_owner, name, desc)` observed across the JAR
    let mut external_calls: HashSet<(String, String, String)> = HashSet::new();
    for m in methods {
        for b in &m.blocks {
            for s in &b.stmts {
                collect_external_invokes_stmt(s, &internal_classes, &mut external_calls);
            }
            collect_external_invokes_term(&b.terminator, &internal_classes, &mut external_calls);
        }
    }

    let mut target_to_family: HashMap<MethodKey, usize> = HashMap::new();
    let mut family_members: Vec<Vec<MethodKey>> = Vec::new();

    // 1. Singleton families for static, private, and non-zero-arg `<init>` methods
    let mut virtual_by_sig: HashMap<(String, String), Vec<String>> = HashMap::new();
    for cf in classes {
        if cf.this_class == "sign/signlink" {
            continue;
        }
        for m in &cf.methods {
            if jdk_callbacks.contains(m.name.as_str()) {
                continue;
            }
            if m.name == "<init>" && m.descriptor == "()V" {
                continue;
            }
            if m.access_flags.is_static() || m.access_flags.is_private() || m.name == "<init>" {
                let key = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
                let fid = family_members.len();
                family_members.push(vec![key.clone()]);
                target_to_family.insert(key, fid);
                // Map subclass static calls (`Sub.staticMethod(...)`) to the same family
                if m.access_flags.is_static() {
                    for sub_cf in classes {
                        if sub_cf.this_class != cf.this_class
                            && is_subtype(&sub_cf.this_class, &cf.this_class)
                            && !sub_cf
                                .methods
                                .iter()
                                .any(|sm| sm.name == m.name && sm.descriptor == m.descriptor)
                        {
                            target_to_family
                                .entry((
                                    sub_cf.this_class.clone(),
                                    m.name.clone(),
                                    m.descriptor.clone(),
                                ))
                                .or_insert(fid);
                        }
                    }
                }
            } else {
                virtual_by_sig
                    .entry((m.name.clone(), m.descriptor.clone()))
                    .or_default()
                    .push(cf.this_class.clone());
            }
        }
    }

    // 2. Union-find virtual override families per `(name, desc)`
    for ((name, desc), owners) in virtual_by_sig {
        let n = owners.len();
        let mut parent: Vec<usize> = (0..n).collect();
        fn find(p: &mut [usize], mut x: usize) -> usize {
            while p[x] != x {
                p[x] = p[p[x]];
                x = p[x];
            }
            x
        }
        for i in 0..n {
            for j in (i + 1)..n {
                if is_subtype(&owners[i], &owners[j]) || is_subtype(&owners[j], &owners[i]) {
                    let ri = find(&mut parent, i);
                    let rj = find(&mut parent, j);
                    if ri != rj {
                        parent[ri] = rj;
                    }
                }
            }
        }
        let mut groups: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for i in 0..n {
            let r = find(&mut parent, i);
            groups.entry(r).or_default().push(owners[i].clone());
        }

        for (_, group_owners) in groups {
            // Exclude if any member is in `sign/signlink` or called via an external supertype
            let is_open = group_owners.iter().any(|o| o == "sign/signlink")
                || external_calls.iter().any(|(ext_owner, en, ed)| {
                    en == &name
                        && ed == &desc
                        && group_owners.iter().any(|o| is_subtype(o, ext_owner))
                });
            if is_open {
                continue;
            }
            let fid = family_members.len();
            let members: Vec<MethodKey> = group_owners
                .iter()
                .map(|o| (o.clone(), name.clone(), desc.clone()))
                .collect();
            for mk in &members {
                target_to_family.insert(mk.clone(), fid);
            }
            // Also map every internal subtype of any member (inherited calls without override)
            for cf in classes {
                if group_owners.iter().any(|o| is_subtype(&cf.this_class, o)) {
                    target_to_family
                        .entry((cf.this_class.clone(), name.clone(), desc.clone()))
                        .or_insert(fid);
                }
            }
            family_members.push(members);
        }
    }

    ClosedMethodFamilies {
        target_to_family,
        family_members,
    }
}

fn collect_external_invokes_expr(
    e: &IrExpr,
    internal: &HashSet<&str>,
    out: &mut HashSet<(String, String, String)>,
) {
    match e {
        IrExpr::Invoke {
            method,
            receiver,
            args,
            ..
        } => {
            if !internal.contains(method.owner.as_str()) {
                out.insert((
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                ));
            }
            if let Some(r) = receiver {
                collect_external_invokes_expr(r, internal, out);
            }
            for a in args {
                collect_external_invokes_expr(a, internal, out);
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_external_invokes_expr(lhs, internal, out);
            collect_external_invokes_expr(rhs, internal, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            collect_external_invokes_expr(operand, internal, out);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_external_invokes_expr(array, internal, out);
            collect_external_invokes_expr(index, internal, out);
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_external_invokes_expr(a, internal, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_external_invokes_cond(cond, internal, out);
            collect_external_invokes_expr(then_expr, internal, out);
            collect_external_invokes_expr(else_expr, internal, out);
        }
        _ => {}
    }
}

fn collect_external_invokes_stmt(
    s: &IrStmt,
    internal: &HashSet<&str>,
    out: &mut HashSet<(String, String, String)>,
) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_external_invokes_expr(value, internal, out),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_external_invokes_expr(array, internal, out);
            collect_external_invokes_expr(index, internal, out);
            collect_external_invokes_expr(value, internal, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_external_invokes_expr(receiver, internal, out);
            collect_external_invokes_expr(value, internal, out);
        }
    }
}

fn collect_external_invokes_cond(
    c: &IrCondition,
    internal: &HashSet<&str>,
    out: &mut HashSet<(String, String, String)>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_external_invokes_expr(lhs, internal, out);
            collect_external_invokes_expr(rhs, internal, out);
        }
        IrCondition::IsNull { expr, .. } => collect_external_invokes_expr(expr, internal, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_external_invokes_cond(a, internal, out);
            collect_external_invokes_cond(b, internal, out);
        }
    }
}

fn collect_external_invokes_term(
    t: &IrTerminator,
    internal: &HashSet<&str>,
    out: &mut HashSet<(String, String, String)>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_external_invokes_cond(cond, internal, out),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_external_invokes_expr(expr, internal, out),
        _ => {}
    }
}

/// Whole-program constant-argument interval analysis for closed internal methods and closed
/// internal virtual-override families.
///
/// For every closed internal method/family, runs an optimistic interprocedural fixed-point
/// (SCCP-style) over reachable blocks and computes `[min, max]` for each integer parameter
/// whenever *all* reachable call sites pass constant integer intervals (including arithmetic /
/// bitwise derivations of caller constant parameters, e.g. `arg0 ^ -1`, `arg0 + 123`).
/// Because unreachable dead branches (such as self-recursive dummy-arg traps `if (arg1 > -78)
/// m(-80, 82, 68)`) are never traversed, they cannot pollute parameter intervals.
pub fn find_param_int_ranges(
    classes: &[ClassFile],
    methods: &[IrMethod],
    hierarchy: &ClassHierarchy,
    const_int_fields: &HashMap<StaticFieldKey, i32>,
) -> ParamRangeMap {
    let families = build_closed_method_families(classes, methods, hierarchy);

    // Precompute readonly parameter locals for every method so we only trust unmodified params.
    let readonly_param_lvs: Vec<Vec<(usize, LocalVar)>> = methods
        .iter()
        .map(|m| {
            let mut written: HashSet<LocalVar> = HashSet::new();
            for b in &m.blocks {
                for s in &b.stmts {
                    if let IrStmt::AssignLocal { dst, .. } = s {
                        written.insert(*dst);
                    }
                    collect_postinc_locals_stmt(s, &mut written);
                }
                collect_postinc_locals_term(&b.terminator, &mut written);
            }
            m.params
                .iter()
                .enumerate()
                .filter_map(|(idx, p)| {
                    if p.ir_type == IrType::Int {
                        let lv = LocalVar {
                            slot: p.slot,
                            bucket: p.ir_type.bucket(),
                        };
                        if !written.contains(&lv) {
                            return Some((idx, lv));
                        }
                    }
                    None
                })
                .collect()
        })
        .collect();

    let method_fids: Vec<Option<usize>> = methods
        .iter()
        .map(|m| {
            let key = (
                m.class_name.clone(),
                m.method_name.clone(),
                m.descriptor.clone(),
            );
            families.target_to_family.get(&key).copied()
        })
        .collect();

    let mut live_families: HashSet<usize> = HashSet::new();
    let mut stats: HashMap<usize, BTreeMap<usize, ArgSummary>> = HashMap::new();
    let mut widen_counts: HashMap<(usize, usize), u8> = HashMap::new();

    for _iter in 0..32 {
        let mut changed = false;
        let mut widened_this_iter: HashSet<(usize, usize)> = HashSet::new();

        for (mi, m) in methods.iter().enumerate() {
            if m.blocks.is_empty() {
                continue;
            }
            let caller_ranges: HashMap<LocalVar, IntDomain> = match method_fids[mi] {
                Some(fid) => {
                    if !live_families.contains(&fid) {
                        continue;
                    }
                    let mut map = HashMap::new();
                    if let Some(fstats) = stats.get(&fid) {
                        for &(pidx, lv) in &readonly_param_lvs[mi] {
                            if let Some(ArgSummary::Domain(dom)) = fstats.get(&pidx) {
                                map.insert(lv, dom.clone());
                            }
                        }
                    }
                    map
                }
                None => HashMap::new(),
            };

            // Determine blocks reachable from entry under `caller_ranges` + `const_int_fields`.
            let reachable =
                reachable_blocks_under_ranges(m, &caller_ranges, const_int_fields, hierarchy);

            for b in &m.blocks {
                if !reachable.contains(&b.id) {
                    continue;
                }
                let mut temp_ranges: HashMap<u32, IntDomain> = HashMap::new();
                for s in &b.stmts {
                    if let IrStmt::AssignTemp { id, value, .. } = s
                        && let Some(r) = eval_call_arg_range(
                            value,
                            &caller_ranges,
                            const_int_fields,
                            &temp_ranges,
                            hierarchy,
                        )
                    {
                        temp_ranges.insert(*id, r);
                    }
                    changed |= collect_call_arg_ranges_stmt(
                        s,
                        &families.target_to_family,
                        &caller_ranges,
                        const_int_fields,
                        &temp_ranges,
                        hierarchy,
                        &mut live_families,
                        &mut stats,
                        &mut widen_counts,
                        &mut widened_this_iter,
                    );
                }
                changed |= collect_call_arg_ranges_term(
                    &b.terminator,
                    &families.target_to_family,
                    &caller_ranges,
                    const_int_fields,
                    &temp_ranges,
                    hierarchy,
                    &mut live_families,
                    &mut stats,
                    &mut widen_counts,
                    &mut widened_this_iter,
                );
            }
        }

        if !changed {
            break;
        }
    }

    let mut result: ParamRangeMap = HashMap::new();
    for (fid, arg_map) in stats {
        let mut ranges = BTreeMap::new();
        for (idx, sum) in arg_map {
            if let ArgSummary::Domain(dom) = sum {
                ranges.insert(idx, dom);
            }
        }
        if !ranges.is_empty() {
            for mkey in &families.family_members[fid] {
                result.insert(mkey.clone(), ranges.clone());
            }
        }
    }
    result
}

fn reachable_blocks_under_ranges(
    m: &IrMethod,
    ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    hierarchy: &ClassHierarchy,
) -> HashSet<u32> {
    let mut visited = HashSet::new();
    if m.blocks.is_empty() {
        return visited;
    }
    let idx_map: HashMap<u32, usize> = m
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let entry = m.blocks[0].id;
    let mut q = VecDeque::new();
    visited.insert(entry);
    q.push_back(entry);

    while let Some(bid) = q.pop_front() {
        let Some(&bi) = idx_map.get(&bid) else {
            continue;
        };
        let b = &m.blocks[bi];
        for e in &b.exception_edges {
            if visited.insert(e.handler_block) {
                q.push_back(e.handler_block);
            }
        }
        match &b.terminator {
            IrTerminator::CondBranch {
                cond,
                true_target,
                false_target,
            } => match eval_range_cond(cond, ranges, const_fields, hierarchy) {
                Some(true) => {
                    if visited.insert(*true_target) {
                        q.push_back(*true_target);
                    }
                }
                Some(false) => {
                    if visited.insert(*false_target) {
                        q.push_back(*false_target);
                    }
                }
                None => {
                    if visited.insert(*true_target) {
                        q.push_back(*true_target);
                    }
                    if visited.insert(*false_target) {
                        q.push_back(*false_target);
                    }
                }
            },
            other => {
                for s in other.successors() {
                    if visited.insert(s) {
                        q.push_back(s);
                    }
                }
            }
        }
    }
    visited
}

#[derive(Clone, PartialEq, Eq)]
enum ArgSummary {
    Domain(IntDomain),
    Top,
}

fn eval_call_arg_range(
    e: &IrExpr,
    caller_ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    temp_ranges: &HashMap<u32, IntDomain>,
    hierarchy: &ClassHierarchy,
) -> Option<IntDomain> {
    eval_range_int_with_temps(e, caller_ranges, const_fields, Some(temp_ranges), hierarchy)
}

#[allow(clippy::too_many_arguments)]
fn record_call_args(
    key: &MethodKey,
    args: &[IrExpr],
    target_to_family: &HashMap<MethodKey, usize>,
    caller_ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    temp_ranges: &HashMap<u32, IntDomain>,
    hierarchy: &ClassHierarchy,
    live_families: &mut HashSet<usize>,
    stats: &mut HashMap<usize, BTreeMap<usize, ArgSummary>>,
    widen_counts: &mut HashMap<(usize, usize), u8>,
    widened_this_iter: &mut HashSet<(usize, usize)>,
) -> bool {
    let mut changed = false;
    if let Some(&fid) = target_to_family.get(key) {
        if live_families.insert(fid) {
            changed = true;
        }
        let entry = stats.entry(fid).or_default();
        for (idx, arg) in args.iter().enumerate() {
            let new_val =
                eval_call_arg_range(arg, caller_ranges, const_fields, temp_ranges, hierarchy);
            match entry.get_mut(&idx) {
                None => {
                    entry.insert(
                        idx,
                        match new_val {
                            Some(dom) => ArgSummary::Domain(dom),
                            None => ArgSummary::Top,
                        },
                    );
                    changed = true;
                }
                Some(ArgSummary::Top) => {}
                Some(s @ ArgSummary::Domain(_)) => match new_val {
                    Some(v_dom) => {
                        if let ArgSummary::Domain(cur) = s {
                            let merged = cur.union(&v_dom);
                            if merged != *cur {
                                if widened_this_iter.insert((fid, idx)) {
                                    let wc = widen_counts.entry((fid, idx)).or_default();
                                    *wc = wc.saturating_add(1);
                                }
                                if widen_counts.get(&(fid, idx)).copied().unwrap_or(0) > 8 {
                                    *s = ArgSummary::Top;
                                } else {
                                    *s = ArgSummary::Domain(merged);
                                }
                                changed = true;
                            }
                        }
                    }
                    None => {
                        *s = ArgSummary::Top;
                        changed = true;
                    }
                },
            }
        }
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn collect_call_arg_ranges_expr(
    e: &IrExpr,
    target_to_family: &HashMap<MethodKey, usize>,
    caller_ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    temp_ranges: &HashMap<u32, IntDomain>,
    hierarchy: &ClassHierarchy,
    live_families: &mut HashSet<usize>,
    stats: &mut HashMap<usize, BTreeMap<usize, ArgSummary>>,
    widen_counts: &mut HashMap<(usize, usize), u8>,
    widened_this_iter: &mut HashSet<(usize, usize)>,
) -> bool {
    let mut changed = false;
    match e {
        IrExpr::Invoke {
            method,
            receiver,
            args,
            ..
        } => {
            if let Some(r) = receiver {
                changed |= collect_call_arg_ranges_expr(
                    r,
                    target_to_family,
                    caller_ranges,
                    const_fields,
                    temp_ranges,
                    hierarchy,
                    live_families,
                    stats,
                    widen_counts,
                    widened_this_iter,
                );
            }
            for a in args {
                changed |= collect_call_arg_ranges_expr(
                    a,
                    target_to_family,
                    caller_ranges,
                    const_fields,
                    temp_ranges,
                    hierarchy,
                    live_families,
                    stats,
                    widen_counts,
                    widened_this_iter,
                );
            }
            let key = (
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            );
            changed |= record_call_args(
                &key,
                args,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            for a in args {
                changed |= collect_call_arg_ranges_expr(
                    a,
                    target_to_family,
                    caller_ranges,
                    const_fields,
                    temp_ranges,
                    hierarchy,
                    live_families,
                    stats,
                    widen_counts,
                    widened_this_iter,
                );
            }
            let key = (class.clone(), "<init>".to_string(), ctor_desc.clone());
            changed |= record_call_args(
                &key,
                args,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            changed |= collect_call_arg_ranges_expr(
                lhs,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
            changed |= collect_call_arg_ranges_expr(
                rhs,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            changed |= collect_call_arg_ranges_expr(
                operand,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            changed |= collect_call_arg_ranges_expr(
                array,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
            changed |= collect_call_arg_ranges_expr(
                index,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                changed |= collect_call_arg_ranges_expr(
                    a,
                    target_to_family,
                    caller_ranges,
                    const_fields,
                    temp_ranges,
                    hierarchy,
                    live_families,
                    stats,
                    widen_counts,
                    widened_this_iter,
                );
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            changed |= collect_call_arg_ranges_cond(
                cond,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
            changed |= collect_call_arg_ranges_expr(
                then_expr,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
            changed |= collect_call_arg_ranges_expr(
                else_expr,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            );
        }
        _ => {}
    }
    changed
}

#[allow(clippy::too_many_arguments)]
fn collect_call_arg_ranges_stmt(
    s: &IrStmt,
    target_to_family: &HashMap<MethodKey, usize>,
    caller_ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    temp_ranges: &HashMap<u32, IntDomain>,
    hierarchy: &ClassHierarchy,
    live_families: &mut HashSet<usize>,
    stats: &mut HashMap<usize, BTreeMap<usize, ArgSummary>>,
    widen_counts: &mut HashMap<(usize, usize), u8>,
    widened_this_iter: &mut HashSet<(usize, usize)>,
) -> bool {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_call_arg_ranges_expr(
            value,
            target_to_family,
            caller_ranges,
            const_fields,
            temp_ranges,
            hierarchy,
            live_families,
            stats,
            widen_counts,
            widened_this_iter,
        ),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_call_arg_ranges_expr(
                array,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            ) | collect_call_arg_ranges_expr(
                index,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            ) | collect_call_arg_ranges_expr(
                value,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            )
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_call_arg_ranges_expr(
                receiver,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            ) | collect_call_arg_ranges_expr(
                value,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_call_arg_ranges_cond(
    cond: &IrCondition,
    target_to_family: &HashMap<MethodKey, usize>,
    caller_ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    temp_ranges: &HashMap<u32, IntDomain>,
    hierarchy: &ClassHierarchy,
    live_families: &mut HashSet<usize>,
    stats: &mut HashMap<usize, BTreeMap<usize, ArgSummary>>,
    widen_counts: &mut HashMap<(usize, usize), u8>,
    widened_this_iter: &mut HashSet<(usize, usize)>,
) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_call_arg_ranges_expr(
                lhs,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            ) | collect_call_arg_ranges_expr(
                rhs,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            )
        }
        IrCondition::IsNull { expr, .. } => collect_call_arg_ranges_expr(
            expr,
            target_to_family,
            caller_ranges,
            const_fields,
            temp_ranges,
            hierarchy,
            live_families,
            stats,
            widen_counts,
            widened_this_iter,
        ),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_call_arg_ranges_cond(
                a,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            ) | collect_call_arg_ranges_cond(
                b,
                target_to_family,
                caller_ranges,
                const_fields,
                temp_ranges,
                hierarchy,
                live_families,
                stats,
                widen_counts,
                widened_this_iter,
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_call_arg_ranges_term(
    t: &IrTerminator,
    target_to_family: &HashMap<MethodKey, usize>,
    caller_ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    temp_ranges: &HashMap<u32, IntDomain>,
    hierarchy: &ClassHierarchy,
    live_families: &mut HashSet<usize>,
    stats: &mut HashMap<usize, BTreeMap<usize, ArgSummary>>,
    widen_counts: &mut HashMap<(usize, usize), u8>,
    widened_this_iter: &mut HashSet<(usize, usize)>,
) -> bool {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_call_arg_ranges_cond(
            cond,
            target_to_family,
            caller_ranges,
            const_fields,
            temp_ranges,
            hierarchy,
            live_families,
            stats,
            widen_counts,
            widened_this_iter,
        ),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_call_arg_ranges_expr(
            expr,
            target_to_family,
            caller_ranges,
            const_fields,
            temp_ranges,
            hierarchy,
            live_families,
            stats,
            widen_counts,
            widened_this_iter,
        ),
        _ => false,
    }
}

/// Folds Jagex dummy-parameter & constant-field opaque predicates using whole-program
/// constant-argument intervals and proven constant integer fields
/// (e.g. `if (arg3 != 5193) return;`, `if (arg0 <= 0) while (i > 0) i++;`,
/// `if (dummy != this.field924) ...`, `var1 = 96 / var1;`).
fn fold_opaque_param_predicates(
    method: &mut IrMethod,
    param_ranges: &ParamRangeMap,
    const_int_fields: &HashMap<StaticFieldKey, i32>,
    hierarchy: &ClassHierarchy,
) -> bool {
    let key = (
        method.class_name.clone(),
        method.method_name.clone(),
        method.descriptor.clone(),
    );
    let ranges = param_ranges.get(&key);
    if std::env::var("LAZARUS_RANGE_DEBUG").is_ok_and(|m| m == format!("{}.{}", key.0, key.1)) {
        eprintln!("[range] {}.{}{}: {:?}", key.0, key.1, key.2, ranges);
    }
    if ranges.is_none() && const_int_fields.is_empty() {
        return false;
    }

    let mut param_lv_to_range: HashMap<LocalVar, IntDomain> = HashMap::new();
    let mut folded_any = false;

    if let Some(ranges) = ranges {
        // Map readonly parameter LocalVars to their proven IntDomains.
        // Also detect Jagex's dead dummy-divide mutation `param = const / param` where `param` is
        // never read afterwards -- remove it so the param stays readonly!
        let mut assign_counts: HashMap<LocalVar, usize> = HashMap::new();
        let mut read_counts: HashMap<LocalVar, usize> = HashMap::new();
        for b in &method.blocks {
            for s in &b.stmts {
                if let IrStmt::AssignLocal { dst, .. } = s {
                    *assign_counts.entry(*dst).or_default() += 1;
                }
                count_local_reads_stmt(s, &mut read_counts);
            }
            count_local_reads_term(&b.terminator, &mut read_counts);
        }

        // Remove dead Jagex dummy-divide statements (`var = intDivide(C, var)` where `var` is a known
        // non-zero constant param and only read inside that single dead divide!).
        for (idx, p) in method.params.iter().enumerate() {
            let Some(dom) = ranges.get(&idx) else {
                continue;
            };
            let lv = LocalVar {
                slot: p.slot,
                bucket: p.ir_type.bucket(),
            };
            if dom.excludes_zero() {
                let writes = assign_counts.get(&lv).copied().unwrap_or(0);
                let reads = read_counts.get(&lv).copied().unwrap_or(0);
                if writes == 1 && reads == 1 {
                    for b in &mut method.blocks {
                        let before = b.stmts.len();
                        b.stmts.retain(|s| {
                            !matches!(
                                s,
                                IrStmt::AssignLocal {
                                    dst,
                                    value: IrExpr::BinOp {
                                        op: crate::types::BinOp::IDiv,
                                        lhs: _,
                                        rhs,
                                        ..
                                    }
                                } if *dst == lv && matches!(rhs.as_ref(), IrExpr::Local(r, _) if *r == lv)
                            )
                        });
                        if b.stmts.len() != before {
                            folded_any = true;
                        }
                    }
                    assign_counts.remove(&lv);
                }
            }
            if assign_counts.get(&lv).copied().unwrap_or(0) == 0 {
                param_lv_to_range.insert(lv, dom.clone());
            }
        }
    }

    if param_lv_to_range.is_empty() && const_int_fields.is_empty() {
        return folded_any;
    }

    // Fold Jagex dummy-param XOR constant obfuscations (`constParam ^ C` -> `v ^ C`) across
    // statements and terminators so downstream calls (e.g. `substring(..., arg0 ^ -83, ...)`)
    // become clean literals and drop their unused dummy parameters.
    let singleton_params: HashMap<LocalVar, i32> = param_lv_to_range
        .iter()
        .filter_map(|(lv, dom)| dom.as_singleton().map(|v| (*lv, v)))
        .collect();
    if !singleton_params.is_empty() {
        for b in &mut method.blocks {
            for s in &mut b.stmts {
                folded_any |= fold_const_param_xors_stmt(s, &singleton_params);
            }
            folded_any |= fold_const_param_xors_term(&mut b.terminator, &singleton_params);
        }
    }

    // The same traps stored to a variable nothing reads afterwards
    // (`i = intDivide(16, intDivide(11 - arg1, 43)); return ids;`).
    let mut dead_trap_stores: Vec<(usize, usize)> = Vec::new();
    for (bi, b) in method.blocks.iter().enumerate() {
        for (k, s) in b.stmts.iter().enumerate() {
            if let IrStmt::AssignLocal { dst, value } = s
                && expr_is_pure_int_trap(value)
                && eval_range_int(value, &param_lv_to_range, const_int_fields, hierarchy).is_some()
                && local_dead_after(method, bi, k, *dst)
            {
                dead_trap_stores.push((bi, k));
            }
        }
    }
    for &(bi, k) in dead_trap_stores.iter().rev() {
        method.blocks[bi].stmts.remove(k);
        folded_any = true;
    }

    for b in &mut method.blocks {
        // Drop provably non-throwing dead pure-integer expression statements
        // (e.g. Jagex's `intRemainder(43, intDivide((arg0 + 12), 61));` dummy-arg div-by-zero traps
        // where the divisor is provably non-zero over the proven parameter range).
        let before = b.stmts.len();
        b.stmts.retain(|s| {
            if let IrStmt::Expr(e) = s
                && expr_is_pure_int_trap(e)
                && eval_range_int(e, &param_lv_to_range, const_int_fields, hierarchy).is_some()
            {
                return false;
            }
            true
        });
        if b.stmts.len() != before {
            folded_any = true;
        }

        if let IrTerminator::CondBranch {
            cond,
            true_target,
            false_target,
        } = &mut b.terminator
        {
            if let Some(val) =
                eval_range_cond(cond, &param_lv_to_range, const_int_fields, hierarchy)
            {
                let target = if val { *true_target } else { *false_target };
                b.terminator = IrTerminator::Goto(target);
                folded_any = true;
            } else if simplify_range_cond(cond, &param_lv_to_range, const_int_fields, hierarchy) {
                folded_any = true;
            }
        }
    }

    if folded_any {
        prune_unreachable_blocks(method);
    }
    folded_any
}

/// Returns true iff `e` is a side-effect-free integer expression whose only possible runtime effect
/// is integer division/remainder by zero (so if `eval_range_int` succeeds without a possible 0
/// divisor, discarding `e` as an `IrStmt::Expr` is 100% semantics-preserving).
fn expr_is_pure_int_trap(e: &IrExpr) -> bool {
    match e {
        IrExpr::IntConst(_) | IrExpr::Local(_, IrType::Int) => true,
        IrExpr::GetField { receiver, ty, .. } => {
            *ty == IrType::Int && matches!(receiver.as_ref(), IrExpr::This(_))
        }
        IrExpr::UnOp { op, operand, .. } => {
            matches!(
                op,
                crate::types::UnOp::INeg
                    | crate::types::UnOp::I2B
                    | crate::types::UnOp::I2S
                    | crate::types::UnOp::I2C
            ) && expr_is_pure_int_trap(operand)
        }
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            matches!(
                op,
                crate::types::BinOp::IAdd
                    | crate::types::BinOp::ISub
                    | crate::types::BinOp::IMul
                    | crate::types::BinOp::IDiv
                    | crate::types::BinOp::IRem
                    | crate::types::BinOp::IAnd
                    | crate::types::BinOp::IOr
                    | crate::types::BinOp::IXor
                    | crate::types::BinOp::IShl
                    | crate::types::BinOp::IShr
                    | crate::types::BinOp::IUShr
            ) && expr_is_pure_int_trap(lhs)
                && expr_is_pure_int_trap(rhs)
        }
        _ => false,
    }
}

fn eval_unop_range(op: crate::types::UnOp, (lo, hi): (i32, i32)) -> Option<(i32, i32)> {
    use crate::types::UnOp;
    match op {
        UnOp::INeg => {
            let n_lo = (-(hi as i64)).try_into().ok()?;
            let n_hi = (-(lo as i64)).try_into().ok()?;
            Some((n_lo, n_hi))
        }
        UnOp::I2B if lo == hi => Some(((lo as i8) as i32, (lo as i8) as i32)),
        UnOp::I2S if lo == hi => Some(((lo as i16) as i32, (lo as i16) as i32)),
        UnOp::I2C if lo == hi => Some(((lo as u16) as i32, (lo as u16) as i32)),
        _ => None,
    }
}

fn eval_binop_range(
    op: crate::types::BinOp,
    (l_lo, l_hi): (i32, i32),
    (r_lo, r_hi): (i32, i32),
) -> Option<(i32, i32)> {
    use crate::types::BinOp;
    match op {
        BinOp::IAdd => {
            let lo = (l_lo as i64 + r_lo as i64).try_into().ok()?;
            let hi = (l_hi as i64 + r_hi as i64).try_into().ok()?;
            Some((lo, hi))
        }
        BinOp::ISub => {
            let lo = (l_lo as i64 - r_hi as i64).try_into().ok()?;
            let hi = (l_hi as i64 - r_lo as i64).try_into().ok()?;
            Some((lo, hi))
        }
        BinOp::IMul => {
            let prods = [
                l_lo as i64 * r_lo as i64,
                l_lo as i64 * r_hi as i64,
                l_hi as i64 * r_lo as i64,
                l_hi as i64 * r_hi as i64,
            ];
            let lo = (*prods.iter().min().unwrap()).try_into().ok()?;
            let hi = (*prods.iter().max().unwrap()).try_into().ok()?;
            Some((lo, hi))
        }
        BinOp::IDiv => {
            // Divisor interval must strictly exclude 0!
            if r_lo <= 0 && r_hi >= 0 {
                return None;
            }
            // Also avoid `i32::MIN / -1` overflow corner
            if l_lo == i32::MIN && r_lo <= -1 && r_hi >= -1 {
                return None;
            }
            let quots = [l_lo / r_lo, l_lo / r_hi, l_hi / r_lo, l_hi / r_hi];
            let lo = *quots.iter().min().unwrap();
            let hi = *quots.iter().max().unwrap();
            Some((lo, hi))
        }
        BinOp::IRem => {
            if r_lo <= 0 && r_hi >= 0 {
                return None;
            }
            if l_lo == i32::MIN && r_lo <= -1 && r_hi >= -1 {
                return None;
            }
            if l_lo == l_hi && r_lo == r_hi {
                let v = l_lo % r_lo;
                return Some((v, v));
            }
            let max_abs_r = (r_lo as i64).abs().max((r_hi as i64).abs());
            let bound: i32 = (max_abs_r - 1).try_into().ok()?;
            Some((-bound, bound))
        }
        BinOp::IAnd if l_lo == l_hi && r_lo == r_hi => {
            let v = l_lo & r_lo;
            Some((v, v))
        }
        BinOp::IOr if l_lo == l_hi && r_lo == r_hi => {
            let v = l_lo | r_lo;
            Some((v, v))
        }
        BinOp::IXor if l_lo == l_hi && r_lo == r_hi => {
            let v = l_lo ^ r_lo;
            Some((v, v))
        }
        BinOp::IShl if l_lo == l_hi && r_lo == r_hi => {
            let v = l_lo.wrapping_shl((r_lo & 31) as u32);
            Some((v, v))
        }
        BinOp::IShr if l_lo == l_hi && r_lo == r_hi => {
            let v = l_lo.wrapping_shr((r_lo & 31) as u32);
            Some((v, v))
        }
        BinOp::IUShr if l_lo == l_hi && r_lo == r_hi => {
            let v = ((l_lo as u32).wrapping_shr((r_lo & 31) as u32)) as i32;
            Some((v, v))
        }
        _ => None,
    }
}

fn eval_unop_domain(op: crate::types::UnOp, dom: &IntDomain) -> Option<IntDomain> {
    use crate::types::UnOp;
    if let IntDomain::Values(set) = dom {
        let mut out = BTreeSet::new();
        for &v in set {
            let res = match op {
                UnOp::INeg => v.wrapping_neg(),
                UnOp::I2B => (v as i8) as i32,
                UnOp::I2S => (v as i16) as i32,
                UnOp::I2C => (v as u16) as i32,
                _ => return None,
            };
            out.insert(res);
        }
        return IntDomain::from_set(out);
    }
    eval_unop_range(op, dom.bounds()).map(|(lo, hi)| IntDomain::Range(lo, hi))
}

fn eval_binop_domain(
    op: crate::types::BinOp,
    lhs: &IntDomain,
    rhs: &IntDomain,
) -> Option<IntDomain> {
    use crate::types::BinOp;
    if let (IntDomain::Values(ls), IntDomain::Values(rs)) = (lhs, rhs)
        && ls.len().saturating_mul(rs.len()) <= 4096
    {
        let mut out = BTreeSet::new();
        for &l in ls {
            for &r in rs {
                let v = match op {
                    BinOp::IAdd => l.wrapping_add(r),
                    BinOp::ISub => l.wrapping_sub(r),
                    BinOp::IMul => l.wrapping_mul(r),
                    BinOp::IDiv => {
                        if r == 0 || (l == i32::MIN && r == -1) {
                            return None;
                        }
                        l / r
                    }
                    BinOp::IRem => {
                        if r == 0 || (l == i32::MIN && r == -1) {
                            return None;
                        }
                        l % r
                    }
                    BinOp::IAnd => l & r,
                    BinOp::IOr => l | r,
                    BinOp::IXor => l ^ r,
                    BinOp::IShl => l.wrapping_shl((r & 31) as u32),
                    BinOp::IShr => l.wrapping_shr((r & 31) as u32),
                    BinOp::IUShr => ((l as u32).wrapping_shr((r & 31) as u32)) as i32,
                    _ => return None,
                };
                out.insert(v);
            }
        }
        return IntDomain::from_set(out);
    }
    eval_binop_range(op, lhs.bounds(), rhs.bounds()).map(|(lo, hi)| IntDomain::Range(lo, hi))
}

fn eval_range_int(
    e: &IrExpr,
    ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    hierarchy: &ClassHierarchy,
) -> Option<IntDomain> {
    eval_range_int_with_temps(e, ranges, const_fields, None, hierarchy)
}

fn eval_range_int_with_temps(
    e: &IrExpr,
    ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    temp_ranges: Option<&HashMap<u32, IntDomain>>,
    hierarchy: &ClassHierarchy,
) -> Option<IntDomain> {
    match e {
        IrExpr::IntConst(v) => Some(IntDomain::singleton(*v)),
        IrExpr::Local(lv, _) => ranges.get(lv).cloned(),
        IrExpr::Temp(id, _) => temp_ranges.and_then(|t| t.get(id).cloned()),
        // getstatic was resolved during lifting. A superclass can declare a different constant
        // with this same name and descriptor.
        IrExpr::GetStatic { field, .. } => const_fields
            .get(&(
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ))
            .copied()
            .map(IntDomain::singleton),
        IrExpr::GetField {
            receiver, field, ..
        } if matches!(receiver.as_ref(), IrExpr::This(_)) => lookup_const_int_field(
            &field.owner,
            &field.name,
            &field.descriptor,
            const_fields,
            hierarchy,
        )
        .map(IntDomain::singleton),
        IrExpr::UnOp { op, operand, .. } => {
            let v =
                eval_range_int_with_temps(operand, ranges, const_fields, temp_ranges, hierarchy)?;
            eval_unop_domain(*op, &v)
        }
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            let l = eval_range_int_with_temps(lhs, ranges, const_fields, temp_ranges, hierarchy)?;
            let r = eval_range_int_with_temps(rhs, ranges, const_fields, temp_ranges, hierarchy)?;
            eval_binop_domain(*op, &l, &r)
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => match eval_range_cond_with_temps(cond, ranges, const_fields, temp_ranges, hierarchy) {
            Some(true) => {
                eval_range_int_with_temps(then_expr, ranges, const_fields, temp_ranges, hierarchy)
            }
            Some(false) => {
                eval_range_int_with_temps(else_expr, ranges, const_fields, temp_ranges, hierarchy)
            }
            None => {
                let t = eval_range_int_with_temps(
                    then_expr,
                    ranges,
                    const_fields,
                    temp_ranges,
                    hierarchy,
                )?;
                let f = eval_range_int_with_temps(
                    else_expr,
                    ranges,
                    const_fields,
                    temp_ranges,
                    hierarchy,
                )?;
                Some(t.union(&f))
            }
        },
        _ => None,
    }
}

fn eval_range_cond(
    cond: &IrCondition,
    ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    hierarchy: &ClassHierarchy,
) -> Option<bool> {
    eval_range_cond_with_temps(cond, ranges, const_fields, None, hierarchy)
}

fn eval_range_cond_with_temps(
    cond: &IrCondition,
    ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    temp_ranges: Option<&HashMap<u32, IntDomain>>,
    hierarchy: &ClassHierarchy,
) -> Option<bool> {
    match cond {
        IrCondition::IntCmp { op, lhs, rhs } => {
            let l_dom =
                eval_range_int_with_temps(lhs, ranges, const_fields, temp_ranges, hierarchy)?;
            let r_dom =
                eval_range_int_with_temps(rhs, ranges, const_fields, temp_ranges, hierarchy)?;
            if let (IntDomain::Values(ls), IntDomain::Values(rs)) = (&l_dom, &r_dom)
                && ls.len().saturating_mul(rs.len()) <= 4096
            {
                let mut all_true = true;
                let mut all_false = true;
                for &l in ls {
                    for &r in rs {
                        let holds = match op {
                            CmpOp::Eq => l == r,
                            CmpOp::Ne => l != r,
                            CmpOp::Lt => l < r,
                            CmpOp::Le => l <= r,
                            CmpOp::Gt => l > r,
                            CmpOp::Ge => l >= r,
                        };
                        if holds {
                            all_false = false;
                        } else {
                            all_true = false;
                        }
                        if !all_true && !all_false {
                            return None;
                        }
                    }
                }
                return if all_true {
                    Some(true)
                } else if all_false {
                    Some(false)
                } else {
                    None
                };
            }
            let (l_lo, l_hi) = l_dom.bounds();
            let (r_lo, r_hi) = r_dom.bounds();
            match op {
                CmpOp::Eq => {
                    if l_lo == l_hi && r_lo == r_hi && l_lo == r_lo {
                        Some(true)
                    } else if l_hi < r_lo || r_hi < l_lo {
                        Some(false)
                    } else {
                        None
                    }
                }
                CmpOp::Ne => {
                    if l_hi < r_lo || r_hi < l_lo {
                        Some(true)
                    } else if l_lo == l_hi && r_lo == r_hi && l_lo == r_lo {
                        Some(false)
                    } else {
                        None
                    }
                }
                CmpOp::Lt => {
                    if l_hi < r_lo {
                        Some(true)
                    } else if l_lo >= r_hi {
                        Some(false)
                    } else {
                        None
                    }
                }
                CmpOp::Le => {
                    if l_hi <= r_lo {
                        Some(true)
                    } else if l_lo > r_hi {
                        Some(false)
                    } else {
                        None
                    }
                }
                CmpOp::Gt => {
                    if l_lo > r_hi {
                        Some(true)
                    } else if l_hi <= r_lo {
                        Some(false)
                    } else {
                        None
                    }
                }
                CmpOp::Ge => {
                    if l_lo >= r_hi {
                        Some(true)
                    } else if l_hi < r_lo {
                        Some(false)
                    } else {
                        None
                    }
                }
            }
        }
        IrCondition::And(a, b) => {
            let ea = eval_range_cond_with_temps(a, ranges, const_fields, temp_ranges, hierarchy);
            let eb = eval_range_cond_with_temps(b, ranges, const_fields, temp_ranges, hierarchy);
            match (ea, eb) {
                (Some(false), _) => Some(false),
                (Some(true), Some(v)) => Some(v),
                _ => None,
            }
        }
        IrCondition::Or(a, b) => {
            let ea = eval_range_cond_with_temps(a, ranges, const_fields, temp_ranges, hierarchy);
            let eb = eval_range_cond_with_temps(b, ranges, const_fields, temp_ranges, hierarchy);
            match (ea, eb) {
                (Some(true), _) => Some(true),
                (Some(false), Some(v)) => Some(v),
                _ => None,
            }
        }
        _ => None,
    }
}

fn simplify_range_cond(
    cond: &mut IrCondition,
    ranges: &HashMap<LocalVar, IntDomain>,
    const_fields: &HashMap<StaticFieldKey, i32>,
    hierarchy: &ClassHierarchy,
) -> bool {
    match cond {
        IrCondition::And(a, b) => {
            if eval_range_cond(a, ranges, const_fields, hierarchy) == Some(true) {
                let replacement = (**b).clone();
                *cond = replacement;
                return true;
            }
            simplify_range_cond(a, ranges, const_fields, hierarchy)
                || simplify_range_cond(b, ranges, const_fields, hierarchy)
        }
        IrCondition::Or(a, b) => {
            if eval_range_cond(a, ranges, const_fields, hierarchy) == Some(false) {
                let replacement = (**b).clone();
                *cond = replacement;
                return true;
            }
            simplify_range_cond(a, ranges, const_fields, hierarchy)
                || simplify_range_cond(b, ranges, const_fields, hierarchy)
        }
        _ => false,
    }
}

fn is_random_obf_int_const(v: i32) -> bool {
    let tz = v.trailing_zeros();
    v.unsigned_abs() > (1 << 24) && tz <= 6 && (v >> tz).unsigned_abs() > (1 << 20)
}

fn fold_const_param_xors_expr(e: &mut IrExpr, singletons: &HashMap<LocalVar, i32>) -> bool {
    use crate::types::BinOp;
    let mut changed = false;
    match e {
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            changed |= fold_const_param_xors_expr(lhs, singletons);
            changed |= fold_const_param_xors_expr(rhs, singletons);
            if *op == BinOp::IXor {
                if let (IrExpr::Local(lv, _), IrExpr::IntConst(c)) = (lhs.as_ref(), rhs.as_ref())
                    && let Some(&v) = singletons.get(lv)
                {
                    *e = IrExpr::IntConst(v ^ *c);
                    return true;
                }
                if let (IrExpr::IntConst(c), IrExpr::Local(lv, _)) = (lhs.as_ref(), rhs.as_ref())
                    && let Some(&v) = singletons.get(lv)
                {
                    *e = IrExpr::IntConst(*c ^ v);
                    return true;
                }
            }
            // Jagex 683-705 injects random 32-bit odd encoder/decoder multipliers as constant
            // method parameters (`field * arg0`, `field - arg0`). Inline those back to literals.
            if matches!(op, BinOp::IMul | BinOp::IAdd | BinOp::ISub) {
                if let IrExpr::Local(lv, _) = lhs.as_ref()
                    && let Some(&v) = singletons.get(lv)
                    && is_random_obf_int_const(v)
                {
                    **lhs = IrExpr::IntConst(v);
                    changed = true;
                }
                if let IrExpr::Local(lv, _) = rhs.as_ref()
                    && let Some(&v) = singletons.get(lv)
                    && is_random_obf_int_const(v)
                {
                    **rhs = IrExpr::IntConst(v);
                    changed = true;
                }
            }
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => {
            changed |= fold_const_param_xors_expr(operand, singletons);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            changed |= fold_const_param_xors_expr(array, singletons);
            changed |= fold_const_param_xors_expr(index, singletons);
            // Jagex 683-705 injects constant `Object[]` / primitive bank indices as constant params
            // (including onto spilled bank locals/temps). Inline proven non-negative singletons.
            if let IrExpr::Local(lv, _) = index.as_ref()
                && let Some(&v) = singletons.get(lv)
                && v >= 0
            {
                **index = IrExpr::IntConst(v);
                changed = true;
            }
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                changed |= fold_const_param_xors_expr(r, singletons);
            }
            for a in args {
                changed |= fold_const_param_xors_expr(a, singletons);
            }
        }
        IrExpr::NewObject { args, .. }
        | IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                changed |= fold_const_param_xors_expr(a, singletons);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            changed |= fold_const_param_xors_cond(cond, singletons);
            changed |= fold_const_param_xors_expr(then_expr, singletons);
            changed |= fold_const_param_xors_expr(else_expr, singletons);
        }
        _ => {}
    }
    changed
}

fn fold_const_param_xors_cond(cond: &mut IrCondition, singletons: &HashMap<LocalVar, i32>) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            fold_const_param_xors_expr(lhs, singletons)
                | fold_const_param_xors_expr(rhs, singletons)
        }
        IrCondition::IsNull { expr, .. } => fold_const_param_xors_expr(expr, singletons),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            fold_const_param_xors_cond(a, singletons) | fold_const_param_xors_cond(b, singletons)
        }
    }
}

fn fold_const_param_xors_stmt(s: &mut IrStmt, singletons: &HashMap<LocalVar, i32>) -> bool {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => fold_const_param_xors_expr(value, singletons),
        IrStmt::PutField {
            receiver, value, ..
        } => {
            fold_const_param_xors_expr(receiver, singletons)
                | fold_const_param_xors_expr(value, singletons)
        }
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            let mut ch = fold_const_param_xors_expr(array, singletons)
                | fold_const_param_xors_expr(index, singletons)
                | fold_const_param_xors_expr(value, singletons);
            if let IrExpr::Local(lv, _) = index
                && let Some(&v) = singletons.get(lv)
                && v >= 0
            {
                *index = IrExpr::IntConst(v);
                ch = true;
            }
            ch
        }
    }
}

fn fold_const_param_xors_term(t: &mut IrTerminator, singletons: &HashMap<LocalVar, i32>) -> bool {
    match t {
        IrTerminator::CondBranch { cond, .. } => fold_const_param_xors_cond(cond, singletons),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => fold_const_param_xors_expr(expr, singletons),
        _ => false,
    }
}

fn equals_overrides_reject_integer(lifted_by_class: &[Vec<IrMethod>]) -> bool {
    for class_irs in lifted_by_class {
        for m in class_irs {
            if m.is_static || m.method_name != "equals" || m.descriptor != "(Ljava/lang/Object;)Z" {
                continue;
            }
            let Some(entry) = m.blocks.first() else {
                return false;
            };
            // Accept standard `if (!(arg0 instanceof ThisClass)) return false;` overrides.
            let ok = if let IrTerminator::CondBranch {
                cond: IrCondition::IntCmp { op, lhs, rhs },
                true_target,
                false_target,
            } = &entry.terminator
            {
                let (expr, zero_on_true) =
                    match (op, lhs, rhs) {
                        (CmpOp::Eq, e, IrExpr::IntConst(0))
                        | (CmpOp::Eq, IrExpr::IntConst(0), e) => (e, true),
                        (CmpOp::Ne, e, IrExpr::IntConst(0))
                        | (CmpOp::Ne, IrExpr::IntConst(0), e) => (e, false),
                        _ => return false,
                    };
                let is_self_instanceof = matches!(
                    expr,
                    IrExpr::InstanceOf {
                        expr: inner,
                        target: IrType::Ref(cls),
                    } if cls == &m.class_name
                        && cls != "java/lang/Integer"
                        && matches!(inner.as_ref(), IrExpr::Local(lv, _) if lv.slot == 1)
                );
                let false_blk = if zero_on_true {
                    *true_target
                } else {
                    *false_target
                };
                let returns_false = m.blocks.iter().any(|b| {
                    b.id == false_blk
                        && b.stmts.is_empty()
                        && matches!(
                            b.terminator,
                            IrTerminator::Return(Some(IrExpr::IntConst(0)))
                        )
                });
                is_self_instanceof && returns_false
            } else {
                false
            };
            if !ok {
                return false;
            }
        }
    }
    true
}

fn is_pure_equals_receiver(e: &IrExpr) -> bool {
    match e {
        IrExpr::Local(..) | IrExpr::Temp(..) | IrExpr::StackReg(..) | IrExpr::GetStatic { .. } => {
            true
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            is_pure_equals_receiver(array) && matches!(index.as_ref(), IrExpr::IntConst(_))
        }
        IrExpr::GetField { receiver, .. } | IrExpr::CheckCast { expr: receiver, .. } => {
            is_pure_equals_receiver(receiver)
        }
        _ => false,
    }
}

fn match_boxed_int_const(e: &IrExpr) -> Option<i32> {
    match e {
        IrExpr::Invoke {
            kind: InvokeKind::Static,
            method,
            args,
            ..
        } if method.owner == "java/lang/Integer"
            && method.name == "valueOf"
            && method.descriptor == "(I)Ljava/lang/Integer;"
            && args.len() == 1 =>
        {
            if let IrExpr::IntConst(k) = args[0] {
                Some(k)
            } else {
                None
            }
        }
        IrExpr::NewExternal {
            class,
            ctor_desc,
            args,
        } if class == "java/lang/Integer" && ctor_desc == "(I)V" && args.len() == 1 => {
            if let IrExpr::IntConst(k) = args[0] {
                Some(k)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn match_equals_int_const(cond: &IrCondition, want_op: CmpOp) -> Option<(&IrExpr, i32)> {
    let IrCondition::IntCmp { op, lhs, rhs } = cond else {
        return None;
    };
    if *op != want_op {
        return None;
    }
    let call = match (lhs, rhs) {
        (e, IrExpr::IntConst(0)) | (IrExpr::IntConst(0), e) => e,
        _ => return None,
    };
    let IrExpr::Invoke {
        kind: InvokeKind::Virtual,
        method,
        receiver: Some(recv),
        args,
        ..
    } = call
    else {
        return None;
    };
    if method.name != "equals" || method.descriptor != "(Ljava/lang/Object;)Z" || args.len() != 1 {
        return None;
    }
    if !is_pure_equals_receiver(recv) {
        return None;
    }
    let k = match_boxed_int_const(&args[0])?;
    Some((recv.as_ref(), k))
}

fn collect_and_conjuncts<'a>(cond: &'a IrCondition, out: &mut Vec<&'a IrCondition>) {
    match cond {
        IrCondition::And(a, b) => {
            collect_and_conjuncts(a, out);
            collect_and_conjuncts(b, out);
        }
        other => out.push(other),
    }
}

fn collect_or_disjuncts<'a>(cond: &'a IrCondition, out: &mut Vec<&'a IrCondition>) {
    match cond {
        IrCondition::Or(a, b) => {
            collect_or_disjuncts(a, out);
            collect_or_disjuncts(b, out);
        }
        other => out.push(other),
    }
}

fn is_const_false_cond(cond: &IrCondition) -> bool {
    matches!(
        cond,
        IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: IrExpr::IntConst(0),
            rhs: IrExpr::IntConst(1),
        }
    )
}

fn is_const_true_cond(cond: &IrCondition) -> bool {
    matches!(
        cond,
        IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: IrExpr::IntConst(0),
            rhs: IrExpr::IntConst(0),
        }
    )
}

fn const_false_cond() -> IrCondition {
    IrCondition::IntCmp {
        op: CmpOp::Eq,
        lhs: IrExpr::IntConst(0),
        rhs: IrExpr::IntConst(1),
    }
}

fn const_true_cond() -> IrCondition {
    IrCondition::IntCmp {
        op: CmpOp::Eq,
        lhs: IrExpr::IntConst(0),
        rhs: IrExpr::IntConst(0),
    }
}

fn simplify_cond_impossible_equals(cond: &mut IrCondition) -> bool {
    let mut changed = false;
    match cond {
        IrCondition::And(a, b) => {
            changed |= simplify_cond_impossible_equals(a);
            changed |= simplify_cond_impossible_equals(b);
            if is_const_false_cond(a) || is_const_false_cond(b) {
                *cond = const_false_cond();
                return true;
            }
            if is_const_true_cond(a) {
                *cond = std::mem::replace(b.as_mut(), const_false_cond());
                return true;
            }
            if is_const_true_cond(b) {
                *cond = std::mem::replace(a.as_mut(), const_false_cond());
                return true;
            }
            let mut parts = Vec::new();
            collect_and_conjuncts(cond, &mut parts);
            let mut seen: Vec<(&IrExpr, i32)> = Vec::new();
            for p in parts {
                if let Some((recv, k)) = match_equals_int_const(p, CmpOp::Ne) {
                    if seen.iter().any(|&(r, k0)| r == recv && k0 != k) {
                        *cond = const_false_cond();
                        return true;
                    }
                    seen.push((recv, k));
                }
            }
        }
        IrCondition::Or(a, b) => {
            changed |= simplify_cond_impossible_equals(a);
            changed |= simplify_cond_impossible_equals(b);
            if is_const_true_cond(a) || is_const_true_cond(b) {
                *cond = const_true_cond();
                return true;
            }
            if is_const_false_cond(a) {
                *cond = std::mem::replace(b.as_mut(), const_false_cond());
                return true;
            }
            if is_const_false_cond(b) {
                *cond = std::mem::replace(a.as_mut(), const_false_cond());
                return true;
            }
            let mut parts = Vec::new();
            collect_or_disjuncts(cond, &mut parts);
            let mut seen: Vec<(&IrExpr, i32)> = Vec::new();
            for p in parts {
                if let Some((recv, k)) = match_equals_int_const(p, CmpOp::Eq) {
                    if seen.iter().any(|&(r, k0)| r == recv && k0 != k) {
                        *cond = const_true_cond();
                        return true;
                    }
                    seen.push((recv, k));
                }
            }
        }
        _ => {}
    }
    changed
}

fn fold_impossible_equals_guards(method: &mut IrMethod) -> bool {
    let mut changed = false;
    for b in &mut method.blocks {
        if let IrTerminator::CondBranch {
            cond,
            true_target,
            false_target,
        } = &mut b.terminator
            && simplify_cond_impossible_equals(cond)
        {
            changed = true;
            if is_const_false_cond(cond) {
                let ft = *false_target;
                b.terminator = IrTerminator::Goto(ft);
            } else if is_const_true_cond(cond) {
                let tt = *true_target;
                b.terminator = IrTerminator::Goto(tt);
            }
        }
    }
    changed
}

/// Re-runs constant integer field inference, virtual-family parameter range analysis, and opaque
/// predicate folding on post-deobfuscation IR (after ZKM flow flags, exception-tracing handlers,
/// and `$tN` temps have been stripped/inlined).
pub fn fold_post_deobf_opaque_predicates(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) {
    let safe_equals = equals_overrides_reject_integer(lifted_by_class);
    for _ in 0..6 {
        let all_methods: Vec<IrMethod> = lifted_by_class
            .iter()
            .flat_map(|v| v.iter().cloned())
            .collect();
        let const_fields = find_constant_int_fields(classes, &all_methods, hierarchy);
        let param_ranges = find_param_int_ranges(classes, &all_methods, hierarchy, &const_fields);
        drop(all_methods);

        let mut any_changed = false;
        for class_irs in lifted_by_class.iter_mut() {
            for m in class_irs.iter_mut() {
                let mut m_changed =
                    fold_opaque_param_predicates(m, &param_ranges, &const_fields, hierarchy);
                if safe_equals {
                    m_changed |= fold_impossible_equals_guards(m);
                }
                if m_changed {
                    any_changed = true;
                    simplify_cfg(m);
                    inline_single_use_locals_and_stacks(m);
                    simplify_int_obfuscations(m);
                    fold_short_circuit_branches(m);
                    simplify_cfg(m);
                    prune_unused_assignments(m, hierarchy);
                }
            }
        }
        if !any_changed {
            break;
        }
    }
}

/// Whole-program dead write-only field elimination (fixed-point).
///
/// Any internal non-`sign/signlink` field with 0 reads across the entire JAR has its pure writes
/// stripped (`this.deadField = pureExpr;` or same-class `Class.deadStatic = pureExpr;`), and any
/// modified methods are re-simplified so dead branches guarding only dead field stores collapse
/// cleanly. Returns the set of internal fields with 0 remaining reads and 0 remaining writes so
/// the emitter can omit their declarations.
pub fn strip_dead_write_only_fields(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) -> HashSet<StaticFieldKey> {
    let mut declared_fields: HashSet<StaticFieldKey> = HashSet::new();
    let mut volatile_fields = HashSet::new();
    for cf in classes {
        // Native code reads the fields of the classes that declare natives (e.g. `nativeid`)
        // without any bytecode doing so.
        if cf.this_class == "sign/signlink" || cf.methods.iter().any(|m| m.access_flags.is_native())
        {
            continue;
        }
        for f in &cf.fields {
            let key = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
            if f.access_flags
                .has(lazarus_classfile::AccessFlags::VOLATILE_OR_BRIDGE)
            {
                volatile_fields.insert(key.clone());
            }
            declared_fields.insert(key);
        }
    }

    let mut pure_factories_and_ctors: Option<HashSet<MethodKey>> = None;
    let mut discarded_reads = None;

    loop {
        let mut read_fields: HashSet<StaticFieldKey> = HashSet::new();
        for class_irs in lifted_by_class.iter() {
            for m in class_irs {
                let owner_cls = m.class_name.as_str();
                for b in &m.blocks {
                    for s in &b.stmts {
                        // Exclude pure self-increment/decrement counter updates
                        // (`Class.counter = Class.counter + 1` or `this.counter = this.counter + 1`)
                        // from counting as external reads (OpenRS2 `CounterTransformer`).
                        if is_self_counter_stmt(s, owner_cls, &declared_fields, hierarchy).is_some()
                        {
                            continue;
                        }
                        collect_all_field_reads_stmt(
                            s,
                            &declared_fields,
                            hierarchy,
                            &mut read_fields,
                        );
                    }
                    collect_all_field_reads_term(
                        &b.terminator,
                        &declared_fields,
                        hierarchy,
                        &mut read_fields,
                    );
                }
            }
        }

        let unread: HashSet<StaticFieldKey> = declared_fields
            .iter()
            .filter(|k| !read_fields.contains(*k) && !volatile_fields.contains(*k))
            .cloned()
            .collect();
        if unread.is_empty() {
            break;
        }
        let pure_string_factories = pure_factories_and_ctors.get_or_insert_with(|| {
            find_pure_string_factories(classes, lifted_by_class, hierarchy, &unread)
        });
        let reads = discarded_reads.get_or_insert_with(|| {
            discarded_reads::DiscardedReads::analyze(classes, lifted_by_class, hierarchy)
        });
        let is_unread = |field: &lazarus_classfile::MemberRef| {
            unread.contains(&discarded_reads::field_key(hierarchy, field))
        };

        let mut any_changed = false;
        for class_irs in lifted_by_class.iter_mut() {
            for m in class_irs.iter_mut() {
                let mut method_changed = false;
                let owner_cls = m.class_name.clone();
                let non_null_params = reads.non_null_params(m);
                for b in &mut m.blocks {
                    let mut new_stmts = Vec::with_capacity(b.stmts.len());
                    for s in b.stmts.drain(..) {
                        if let Some(k) =
                            is_self_counter_stmt(&s, &owner_cls, &declared_fields, hierarchy)
                            && unread.contains(&k)
                        {
                            method_changed = true;
                            continue;
                        }
                        let value = match &s {
                            IrStmt::PutField {
                                receiver: IrExpr::This(_),
                                field,
                                value,
                            } if is_unread(field) => value,
                            IrStmt::PutStatic { field, value }
                                if (field.owner == owner_cls
                                    || matches!(
                                        value,
                                        IrExpr::IntConst(_)
                                            | IrExpr::LongConst(_)
                                            | IrExpr::FloatConst(_)
                                            | IrExpr::DoubleConst(_)
                                            | IrExpr::Null
                                            | IrExpr::StringConst(_)
                                    ))
                                    && is_unread(field) =>
                            {
                                value
                            }
                            IrStmt::Expr(value @ IrExpr::GetField { field, .. })
                                if reads.is_plain(field) =>
                            {
                                value
                            }
                            IrStmt::Expr(value)
                                if m.method_name == "<clinit>"
                                    && !matches!(value, IrExpr::GetField { .. })
                                    && !dead_field_rhs_has_side_effect(
                                        value,
                                        pure_string_factories,
                                    ) =>
                            {
                                method_changed = true;
                                continue;
                            }
                            _ => {
                                new_stmts.push(s);
                                continue;
                            }
                        };
                        method_changed = true;
                        let effect = reads.discard(
                            value,
                            &owner_cls,
                            &non_null_params,
                            &new_stmts,
                            pure_string_factories,
                        );
                        new_stmts.extend(effect);
                    }
                    b.stmts = new_stmts;
                }
                if method_changed {
                    any_changed = true;
                    simplify_cfg(m);
                    inline_single_use_locals_and_stacks(m);
                    fold_short_circuit_branches(m);
                    simplify_cfg(m);
                    prune_unused_assignments(m, hierarchy);
                }
            }
        }
        if !any_changed {
            break;
        }
    }

    // Return all internal non-signlink fields that now have 0 reads AND 0 remaining writes.
    let mut touched_fields: HashSet<StaticFieldKey> = HashSet::new();
    for class_irs in lifted_by_class.iter() {
        for m in class_irs {
            for b in &m.blocks {
                for s in &b.stmts {
                    collect_all_field_reads_stmt(
                        s,
                        &declared_fields,
                        hierarchy,
                        &mut touched_fields,
                    );
                    match s {
                        IrStmt::PutField { field, .. } | IrStmt::PutStatic { field, .. } => {
                            if let Some(k) = resolve_field_key(
                                &field.owner,
                                &field.name,
                                &field.descriptor,
                                &declared_fields,
                                hierarchy,
                            ) {
                                touched_fields.insert(k);
                            }
                        }
                        _ => {}
                    }
                }
                collect_all_field_reads_term(
                    &b.terminator,
                    &declared_fields,
                    hierarchy,
                    &mut touched_fields,
                );
            }
        }
    }

    declared_fields
        .into_iter()
        .filter(|k| !touched_fields.contains(k) && !volatile_fields.contains(k))
        .collect()
}

/// Returns true iff `value` has an observable side effect that must be preserved even when the
/// dead write-only field it was being stored into is deleted.
///
/// Treats constant-size non-negative array allocations (`new T[N]`, `new T[M][N]`, pure array
/// literals) and calls to proven-pure string-wrapper/interning factories (with constant args) as
/// observationally pure so deleting dead fields leaves zero orphan statements in `<clinit>`.
fn dead_field_rhs_has_side_effect(
    value: &IrExpr,
    pure_string_factories: &HashSet<MethodKey>,
) -> bool {
    match value {
        IrExpr::NewArray { length, .. } => {
            !matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
        }
        IrExpr::MultiANewArray { dims, .. } => !dims
            .iter()
            .all(|d| matches!(d, IrExpr::IntConst(n) if *n >= 0)),
        IrExpr::ArrayInit { elements, .. } => elements
            .iter()
            .any(|el| dead_field_rhs_has_side_effect(el, pure_string_factories)),
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            let key = (class.clone(), "<init>".to_string(), ctor_desc.clone());
            if pure_string_factories.contains(&key)
                && args.iter().all(|a| match a {
                    IrExpr::Null
                    | IrExpr::IntConst(_)
                    | IrExpr::LongConst(_)
                    | IrExpr::FloatConst(_)
                    | IrExpr::DoubleConst(_)
                    | IrExpr::StringConst(_) => true,
                    IrExpr::NewArray { length, .. } => {
                        matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
                    }
                    _ => false,
                })
            {
                false
            } else {
                true
            }
        }
        IrExpr::Invoke {
            kind: InvokeKind::Static,
            method,
            args,
            ..
        } => {
            // `java.lang.Math` computes a number from its arguments (only `random` has state)
            if matches!(
                method.owner.as_str(),
                "java/lang/Math" | "java/lang/StrictMath"
            ) && method.name != "random"
            {
                return args
                    .iter()
                    .any(|a| dead_field_rhs_has_side_effect(a, pure_string_factories));
            }
            let key = (
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            );
            if pure_string_factories.contains(&key)
                && args
                    .iter()
                    .all(|a| matches!(a, IrExpr::StringConst(_) | IrExpr::IntConst(_)))
            {
                false
            } else {
                true
            }
        }
        _ => expr_has_side_effect(value),
    }
}

/// Detects internal static string-wrapper/interning factory methods `(String, [int...]) -> InternalObj`
/// and pure internal constructors (`<init>`) whose transitive execution performs no external I/O or
/// observable global state mutations (any `PutStatic` only mutates dead/unread counter fields or
/// private cache/intern fields that are exclusively read inside the returned wrapper class or the
/// factory class itself).
fn find_pure_string_factories(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
    unread_fields: &HashSet<StaticFieldKey>,
) -> HashSet<MethodKey> {
    let internal_classes: HashSet<&str> = classes.iter().map(|c| c.this_class.as_str()).collect();
    let mut method_index: HashMap<MethodKey, &IrMethod> = HashMap::new();
    let mut static_field_readers: HashMap<StaticFieldKey, HashSet<String>> = HashMap::new();

    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            method_index.insert(
                (
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                ),
                ir,
            );
            let mut reads = HashSet::new();
            for b in &ir.blocks {
                for s in &b.stmts {
                    collect_static_reads_for_purity_stmt(s, &mut reads);
                }
                collect_static_reads_for_purity_term(&b.terminator, &mut reads);
            }
            for fk in reads {
                static_field_readers
                    .entry(fk)
                    .or_default()
                    .insert(cf.this_class.clone());
            }
        }
    }

    let mut result = HashSet::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        if cf.this_class == "sign/signlink" {
            continue;
        }
        for ir in irs {
            if ir.method_name == "<clinit>" {
                continue;
            }
            let is_ctor = ir.method_name == "<init>";
            let ret_cls = if is_ctor {
                cf.this_class.clone()
            } else {
                if !ir.is_static {
                    continue;
                }
                let IrType::Ref(rc) = IrType::from_return_type(&ir.return_type) else {
                    continue;
                };
                if !internal_classes.contains(rc.as_str()) {
                    continue;
                }
                // Must take at least one `java/lang/String` param and only `String`/`Int` params
                let has_str_param = ir
                    .params
                    .iter()
                    .any(|p| matches!(&p.ir_type, IrType::Ref(c) if c == "java/lang/String"));
                let all_simple_params = ir.params.iter().all(|p| {
                    matches!(&p.ir_type, IrType::Int)
                        || matches!(&p.ir_type, IrType::Ref(c) if c == "java/lang/String")
                });
                if !has_str_param || !all_simple_params {
                    continue;
                }
                rc
            };

            // BFS through all transitively called methods to verify observational purity
            let root = (
                cf.this_class.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            let mut visited: HashSet<MethodKey> = HashSet::new();
            let mut q: VecDeque<MethodKey> = VecDeque::new();
            visited.insert(root.clone());
            q.push_back(root.clone());
            let mut is_pure = true;

            while let Some(mk) = q.pop_front() {
                if visited.len() > 32 {
                    is_pure = false;
                    break;
                }
                let Some(&cur) = method_index.get(&mk) else {
                    is_pure = false;
                    break;
                };
                let mut calls = Vec::new();
                let mut put_statics = Vec::new();
                for b in &cur.blocks {
                    for s in &b.stmts {
                        if let IrStmt::PutStatic { field, .. } = s {
                            put_statics.push((
                                field.owner.clone(),
                                field.name.clone(),
                                field.descriptor.clone(),
                            ));
                        }
                        collect_purity_calls_stmt(s, &mut calls);
                    }
                    collect_purity_calls_term(&b.terminator, &mut calls);
                }

                // Every written live static field must only ever be read by `ret_cls` or
                // `cf.this_class` (and for constructors, no live static field writes at all).
                for fk in put_statics {
                    if unread_fields.contains(&fk) {
                        continue;
                    }
                    if is_ctor {
                        is_pure = false;
                        break;
                    }
                    if let Some(readers) = static_field_readers.get(&fk)
                        && readers.iter().any(|r| r != &ret_cls && r != &cf.this_class)
                    {
                        is_pure = false;
                        break;
                    }
                }
                if !is_pure {
                    break;
                }

                for (kind, owner, name, desc) in calls {
                    if !internal_classes.contains(owner.as_str()) {
                        let allowed_jdk = matches!(
                            (owner.as_str(), name.as_str()),
                            ("java/lang/Object", "<init>")
                                | ("java/lang/String", _)
                                | ("java/lang/System", "arraycopy")
                                | ("java/lang/Class", "forName")
                                | ("java/lang/Throwable", "getMessage")
                                | ("java/lang/Exception", "getMessage")
                                | ("java/lang/RuntimeException", "getMessage")
                                | ("java/lang/ClassNotFoundException", "getMessage")
                                | ("java/lang/IllegalArgumentException", "<init>")
                                | ("java/lang/NoClassDefFoundError", "<init>")
                                | ("java/lang/NoClassDefFoundError", "initCause")
                                | ("java/lang/Throwable", "initCause")
                        );
                        if !allowed_jdk {
                            is_pure = false;
                            break;
                        }
                        continue;
                    }
                    if kind == InvokeKind::Interface {
                        is_pure = false;
                        break;
                    }
                    let mut c_opt = Some(owner.as_str());
                    let mut found = false;
                    while let Some(c) = c_opt {
                        let target = (c.to_string(), name.clone(), desc.clone());
                        if method_index.contains_key(&target) {
                            if visited.insert(target.clone()) {
                                q.push_back(target);
                            }
                            found = true;
                            break;
                        }
                        c_opt = hierarchy.superclass(c);
                    }
                    if !found {
                        is_pure = false;
                        break;
                    }
                }
                if !is_pure {
                    break;
                }
            }

            if is_pure {
                result.insert(root);
            }
        }
    }
    result
}

fn collect_static_reads_for_purity_expr(e: &IrExpr, out: &mut HashSet<StaticFieldKey>) {
    match e {
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            out.insert((
                field.owner.clone(),
                field.name.clone(),
                field.descriptor.clone(),
            ));
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_static_reads_for_purity_expr(lhs, out);
            collect_static_reads_for_purity_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => {
            collect_static_reads_for_purity_expr(operand, out);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_static_reads_for_purity_expr(array, out);
            collect_static_reads_for_purity_expr(index, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_static_reads_for_purity_expr(r, out);
            }
            for a in args {
                collect_static_reads_for_purity_expr(a, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_static_reads_for_purity_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_static_reads_for_purity_cond(cond, out);
            collect_static_reads_for_purity_expr(then_expr, out);
            collect_static_reads_for_purity_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_static_reads_for_purity_cond(c: &IrCondition, out: &mut HashSet<StaticFieldKey>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_static_reads_for_purity_expr(lhs, out);
            collect_static_reads_for_purity_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_static_reads_for_purity_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_static_reads_for_purity_cond(a, out);
            collect_static_reads_for_purity_cond(b, out);
        }
    }
}

fn collect_static_reads_for_purity_stmt(s: &IrStmt, out: &mut HashSet<StaticFieldKey>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_static_reads_for_purity_expr(value, out),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_static_reads_for_purity_expr(array, out);
            collect_static_reads_for_purity_expr(index, out);
            collect_static_reads_for_purity_expr(value, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_static_reads_for_purity_expr(receiver, out);
            collect_static_reads_for_purity_expr(value, out);
        }
    }
}

fn collect_static_reads_for_purity_term(t: &IrTerminator, out: &mut HashSet<StaticFieldKey>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_static_reads_for_purity_cond(cond, out),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_static_reads_for_purity_expr(expr, out),
        _ => {}
    }
}

fn collect_purity_calls_expr(e: &IrExpr, out: &mut Vec<(InvokeKind, String, String, String)>) {
    match e {
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if let Some(r) = receiver {
                collect_purity_calls_expr(r, out);
            }
            for a in args {
                collect_purity_calls_expr(a, out);
            }
            out.push((
                *kind,
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            ));
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            for a in args {
                collect_purity_calls_expr(a, out);
            }
            out.push((
                InvokeKind::Special,
                class.clone(),
                "<init>".to_string(),
                ctor_desc.clone(),
            ));
        }
        IrExpr::NewExternal {
            class,
            ctor_desc,
            args,
        } => {
            for a in args {
                collect_purity_calls_expr(a, out);
            }
            out.push((
                InvokeKind::Special,
                class.clone(),
                "<init>".to_string(),
                ctor_desc.clone(),
            ));
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_purity_calls_expr(lhs, out);
            collect_purity_calls_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => collect_purity_calls_expr(operand, out),
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_purity_calls_expr(array, out);
            collect_purity_calls_expr(index, out);
        }
        IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_purity_calls_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_purity_calls_cond(cond, out);
            collect_purity_calls_expr(then_expr, out);
            collect_purity_calls_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_purity_calls_cond(c: &IrCondition, out: &mut Vec<(InvokeKind, String, String, String)>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_purity_calls_expr(lhs, out);
            collect_purity_calls_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_purity_calls_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_purity_calls_cond(a, out);
            collect_purity_calls_cond(b, out);
        }
    }
}

fn collect_purity_calls_stmt(s: &IrStmt, out: &mut Vec<(InvokeKind, String, String, String)>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_purity_calls_expr(value, out),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_purity_calls_expr(array, out);
            collect_purity_calls_expr(index, out);
            collect_purity_calls_expr(value, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_purity_calls_expr(receiver, out);
            collect_purity_calls_expr(value, out);
        }
    }
}

fn collect_purity_calls_term(
    t: &IrTerminator,
    out: &mut Vec<(InvokeKind, String, String, String)>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_purity_calls_cond(cond, out),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_purity_calls_expr(expr, out),
        _ => {}
    }
}

/// Returns `Some(field_key)` iff `s` is a pure self-increment/decrement counter update
/// (`Owner.f = Owner.f ± const`, `this.f = this.f ± const`, or `Owner.f++` as a statement).
fn is_self_counter_stmt(
    s: &IrStmt,
    _owner_cls: &str,
    declared: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
) -> Option<StaticFieldKey> {
    use crate::types::BinOp;
    match s {
        IrStmt::PutStatic { field, value } => {
            let k = resolve_field_key(
                &field.owner,
                &field.name,
                &field.descriptor,
                declared,
                hierarchy,
            )?;
            if let IrExpr::BinOp { op, lhs, rhs, .. } = value {
                let is_self_read = |e: &IrExpr| -> bool {
                    matches!(e, IrExpr::GetStatic { field: rf, .. }
                        if resolve_field_key(&rf.owner, &rf.name, &rf.descriptor, declared, hierarchy)
                            .as_ref()
                            == Some(&k))
                };
                match op {
                    BinOp::IAdd => {
                        if (is_self_read(lhs) && matches!(rhs.as_ref(), IrExpr::IntConst(_)))
                            || (is_self_read(rhs) && matches!(lhs.as_ref(), IrExpr::IntConst(_)))
                        {
                            return Some(k);
                        }
                    }
                    BinOp::ISub => {
                        if is_self_read(lhs) && matches!(rhs.as_ref(), IrExpr::IntConst(_)) {
                            return Some(k);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        IrStmt::PutField {
            receiver,
            field,
            value,
        } if matches!(receiver, IrExpr::This(_)) => {
            let k = resolve_field_key(
                &field.owner,
                &field.name,
                &field.descriptor,
                declared,
                hierarchy,
            )?;
            if let IrExpr::BinOp { op, lhs, rhs, .. } = value {
                let is_self_read = |e: &IrExpr| -> bool {
                    matches!(
                        e,
                        IrExpr::GetField { receiver: rr, field: rf, .. }
                            if matches!(rr.as_ref(), IrExpr::This(_))
                                && resolve_field_key(&rf.owner, &rf.name, &rf.descriptor, declared, hierarchy)
                                    .as_ref()
                                    == Some(&k)
                    )
                };
                match op {
                    BinOp::IAdd => {
                        if (is_self_read(lhs) && matches!(rhs.as_ref(), IrExpr::IntConst(_)))
                            || (is_self_read(rhs) && matches!(lhs.as_ref(), IrExpr::IntConst(_)))
                        {
                            return Some(k);
                        }
                    }
                    BinOp::ISub => {
                        if is_self_read(lhs) && matches!(rhs.as_ref(), IrExpr::IntConst(_)) {
                            return Some(k);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        IrStmt::Expr(IrExpr::PostIncStatic { field, .. }) => resolve_field_key(
            &field.owner,
            &field.name,
            &field.descriptor,
            declared,
            hierarchy,
        ),
        IrStmt::Expr(IrExpr::PostIncField {
            receiver, field, ..
        }) if matches!(receiver.as_ref(), IrExpr::This(_)) => resolve_field_key(
            &field.owner,
            &field.name,
            &field.descriptor,
            declared,
            hierarchy,
        ),
        _ => None,
    }
}

fn collect_all_field_reads_expr(
    e: &IrExpr,
    declared: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
    out: &mut HashSet<StaticFieldKey>,
) {
    match e {
        IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
            if let Some(k) = resolve_field_key(
                &field.owner,
                &field.name,
                &field.descriptor,
                declared,
                hierarchy,
            ) {
                out.insert(k);
            }
        }
        IrExpr::GetField {
            receiver, field, ..
        }
        | IrExpr::PostIncField {
            receiver, field, ..
        } => {
            collect_all_field_reads_expr(receiver, declared, hierarchy, out);
            if let Some(k) = resolve_field_key(
                &field.owner,
                &field.name,
                &field.descriptor,
                declared,
                hierarchy,
            ) {
                out.insert(k);
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_all_field_reads_expr(lhs, declared, hierarchy, out);
            collect_all_field_reads_expr(rhs, declared, hierarchy, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            collect_all_field_reads_expr(operand, declared, hierarchy, out);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_all_field_reads_expr(array, declared, hierarchy, out);
            collect_all_field_reads_expr(index, declared, hierarchy, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_all_field_reads_expr(r, declared, hierarchy, out);
            }
            for a in args {
                collect_all_field_reads_expr(a, declared, hierarchy, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_all_field_reads_expr(a, declared, hierarchy, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_all_field_reads_cond(cond, declared, hierarchy, out);
            collect_all_field_reads_expr(then_expr, declared, hierarchy, out);
            collect_all_field_reads_expr(else_expr, declared, hierarchy, out);
        }
        _ => {}
    }
}

fn collect_all_field_reads_stmt(
    s: &IrStmt,
    declared: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
    out: &mut HashSet<StaticFieldKey>,
) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => {
            collect_all_field_reads_expr(value, declared, hierarchy, out)
        }
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_all_field_reads_expr(array, declared, hierarchy, out);
            collect_all_field_reads_expr(index, declared, hierarchy, out);
            collect_all_field_reads_expr(value, declared, hierarchy, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_all_field_reads_expr(receiver, declared, hierarchy, out);
            collect_all_field_reads_expr(value, declared, hierarchy, out);
        }
    }
}

fn collect_all_field_reads_cond(
    c: &IrCondition,
    declared: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
    out: &mut HashSet<StaticFieldKey>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_all_field_reads_expr(lhs, declared, hierarchy, out);
            collect_all_field_reads_expr(rhs, declared, hierarchy, out);
        }
        IrCondition::IsNull { expr, .. } => {
            collect_all_field_reads_expr(expr, declared, hierarchy, out)
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_all_field_reads_cond(a, declared, hierarchy, out);
            collect_all_field_reads_cond(b, declared, hierarchy, out);
        }
    }
}

fn collect_all_field_reads_term(
    t: &IrTerminator,
    declared: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
    out: &mut HashSet<StaticFieldKey>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => {
            collect_all_field_reads_cond(cond, declared, hierarchy, out)
        }
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_all_field_reads_expr(expr, declared, hierarchy, out),
        _ => {}
    }
}

/// Maps any closed internal call/method target `(owner, name, descriptor)` to the set of
/// original JVM parameter indices (`0..params.len()`) that are completely unused and can be
/// safely omitted from declarations and call sites.
pub type DroppedParamsMap = HashMap<MethodKey, BTreeSet<usize>>;

/// Whole-program unused dummy parameter elimination (fixed-point, revision-agnostic).
///
/// For every closed internal method or closed internal virtual-override family that has at least
/// one call site across the JAR (excluding `<clinit>`, `main`, `sign/signlink`, JDK overrides,
/// and `excluded_methods` such as BZip2 WASM hooks), identifies parameter indices `idx` where:
/// 1. Every concrete member of the family has 0 reads and 0 writes (`AssignLocal` / `PostIncLocal`)
///    of parameter `idx`'s `LocalVar` (ignoring arguments already proven dropped in earlier passes),
/// 2. Every call site (`Invoke` / `NewObject`) targeting any member or inherited subtype in the
///    family passes a side-effect-free argument expression (`!expr_has_side_effect`) at `args[idx]`,
/// 3. For `<init>` constructors on multi-constructor classes, dropping `idx` preserves pairwise
///    runtime disambiguability (`(arity, ParamRuntimeTag list)`) and never collapses a constructor
///    to 0 args if doing so could collide with an implicit 0-arg constructor.
pub fn find_unused_dummy_params(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
    excluded_methods: &BTreeSet<MethodKey>,
    can_initialize: &BTreeSet<String>,
) -> DroppedParamsMap {
    let all_methods: Vec<IrMethod> = lifted_by_class
        .iter()
        .flat_map(|v| v.iter().cloned())
        .collect();
    let families = build_closed_method_families(classes, &all_methods, hierarchy);

    // Map declared MethodKey -> &IrMethod for quick lookup
    let mut method_by_key: HashMap<MethodKey, &IrMethod> = HashMap::new();
    for m in &all_methods {
        method_by_key.insert(
            (
                m.class_name.clone(),
                m.method_name.clone(),
                m.descriptor.clone(),
            ),
            m,
        );
    }

    // Precompute all target keys belonging to each family ID (declared + inherited targets)
    let mut family_all_targets: Vec<Vec<MethodKey>> =
        vec![Vec::new(); families.family_members.len()];
    for (tkey, &fid) in &families.target_to_family {
        family_all_targets[fid].push(tkey.clone());
    }

    // Track which classes have multiple `<init>` constructors so we guard overload disambiguation
    let mut ctors_by_class: HashMap<String, Vec<MethodKey>> = HashMap::new();
    for cf in classes {
        let ctors: Vec<MethodKey> = cf
            .methods
            .iter()
            .filter(|m| m.name == "<init>")
            .map(|m| (cf.this_class.clone(), m.name.clone(), m.descriptor.clone()))
            .collect();
        if ctors.len() > 1 {
            ctors_by_class.insert(cf.this_class.clone(), ctors);
        }
    }

    // Collect per-family call counts and whether each arg index is side-effect-free at ALL call sites
    let mut family_call_count: Vec<usize> = vec![0; families.family_members.len()];
    let mut family_arg_impure: Vec<HashSet<usize>> =
        vec![HashSet::new(); families.family_members.len()];
    for m in &all_methods {
        let mut visit = |expr: &IrExpr| {
            let (owner, name, desc, args) = match expr {
                IrExpr::Invoke { method, args, .. } => (
                    &method.owner,
                    method.name.as_str(),
                    &method.descriptor,
                    args,
                ),
                IrExpr::NewObject {
                    class,
                    ctor_desc,
                    args,
                } => (class, "<init>", ctor_desc, args),
                _ => return,
            };
            let key = (owner.clone(), name.to_owned(), desc.clone());
            if let Some(&fid) = families.target_to_family.get(&key) {
                family_call_count[fid] += 1;
                for (i, arg) in args.iter().enumerate() {
                    if !crate::temps::can_discard(arg, hierarchy, |owner| {
                        owner != m.class_name && can_initialize.contains(owner)
                    }) {
                        family_arg_impure[fid].insert(i);
                    }
                }
            }
        };
        for b in &m.blocks {
            for s in &b.stmts {
                for e in crate::temps::stmt_exprs(s) {
                    crate::temps::visit_exprs_pub(e, &mut visit);
                }
            }
            crate::temps::term_visit(&b.terminator, &mut visit);
        }
    }

    let mut dropped: DroppedParamsMap = HashMap::new();

    // Fixed-point loop (up to 4 passes) to catch transitive dummy chains `A(dummy) -> B(dummy)`
    for _ in 0..4 {
        let mut changed = false;

        // Compute used locals per declared method, ignoring args already in `dropped`
        let mut method_used_locals: HashMap<MethodKey, HashSet<LocalVar>> = HashMap::new();
        for (mkey, m) in &method_by_key {
            if m.blocks.is_empty() {
                continue;
            }
            let mut used: HashSet<LocalVar> = HashSet::new();
            for b in &m.blocks {
                for s in &b.stmts {
                    collect_used_locals_skip_dropped_stmt(s, &dropped, &mut used);
                }
                collect_used_locals_skip_dropped_term(&b.terminator, &dropped, &mut used);
            }
            method_used_locals.insert(mkey.clone(), used);
        }

        for (fid, members) in families.family_members.iter().enumerate() {
            if family_call_count[fid] == 0 {
                continue;
            }
            if members.iter().any(|mk| excluded_methods.contains(mk)) {
                continue;
            }
            // Require at least one concrete method body in the family
            let concrete: Vec<&IrMethod> = members
                .iter()
                .filter_map(|mk| method_by_key.get(mk).copied())
                .filter(|m| !m.blocks.is_empty())
                .collect();
            if concrete.is_empty() {
                continue;
            }
            let param_count = concrete[0].params.len();
            if param_count == 0 {
                continue;
            }
            if !concrete.iter().all(|m| m.params.len() == param_count) {
                continue;
            }

            let cur_dropped = dropped.get(&members[0]).cloned().unwrap_or_default();
            let mut candidate_drops: Vec<usize> = Vec::new();
            for idx in 0..param_count {
                if cur_dropped.contains(&idx) {
                    continue;
                }
                if family_arg_impure[fid].contains(&idx) {
                    continue;
                }
                let unused_in_all = concrete.iter().all(|m| {
                    let p = &m.params[idx];
                    let lv = LocalVar {
                        slot: p.slot,
                        bucket: p.ir_type.bucket(),
                    };
                    let mk = (
                        m.class_name.clone(),
                        m.method_name.clone(),
                        m.descriptor.clone(),
                    );
                    method_used_locals
                        .get(&mk)
                        .is_none_or(|used| !used.contains(&lv))
                });
                if unused_in_all {
                    candidate_drops.push(idx);
                }
            }
            if candidate_drops.is_empty() {
                continue;
            }

            let mut accepted = cur_dropped.clone();
            let is_multi_ctor = members.len() == 1
                && members[0].1 == "<init>"
                && ctors_by_class.contains_key(&members[0].0);

            if is_multi_ctor {
                let cls = &members[0].0;
                let sibling_ctors = &ctors_by_class[cls];
                for idx in candidate_drops {
                    let mut trial = accepted.clone();
                    trial.insert(idx);
                    // Never collapse a multi-ctor class constructor to 0 args (avoids zero_collision)
                    if trial.len() >= param_count {
                        continue;
                    }
                    if ctors_remain_disambiguable(
                        sibling_ctors,
                        &members[0],
                        &trial,
                        &dropped,
                        &method_by_key,
                    ) {
                        accepted.insert(idx);
                    }
                }
            } else {
                for idx in candidate_drops {
                    accepted.insert(idx);
                }
            }

            if accepted.len() > cur_dropped.len() {
                changed = true;
                for tkey in &family_all_targets[fid] {
                    dropped.insert(tkey.clone(), accepted.clone());
                }
            }
        }

        if !changed {
            break;
        }
    }

    dropped
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CtorParamTag {
    Boolean,
    Number,
    BigInt,
    RefOrArray,
}

impl CtorParamTag {
    fn from_field_type(ft: &lazarus_classfile::FieldType) -> Self {
        use lazarus_classfile::{BaseType, FieldType};
        match ft {
            FieldType::Base(BaseType::Boolean) => Self::Boolean,
            FieldType::Base(BaseType::Long) => Self::BigInt,
            FieldType::Base(_) => Self::Number,
            FieldType::Object(_) | FieldType::Array(_) => Self::RefOrArray,
        }
    }
}

fn ctors_remain_disambiguable(
    sibling_ctors: &[MethodKey],
    target_ctor: &MethodKey,
    target_trial_dropped: &BTreeSet<usize>,
    dropped: &DroppedParamsMap,
    method_by_key: &HashMap<MethodKey, &IrMethod>,
) -> bool {
    let mut sigs: Vec<Vec<CtorParamTag>> = Vec::with_capacity(sibling_ctors.len());
    for mk in sibling_ctors {
        let Some(m) = method_by_key.get(mk) else {
            return false;
        };
        let dset = if mk == target_ctor {
            Some(target_trial_dropped)
        } else {
            dropped.get(mk)
        };
        let tags: Vec<CtorParamTag> = m
            .params
            .iter()
            .enumerate()
            .filter(|(i, _)| dset.is_none_or(|s| !s.contains(i)))
            .map(|(_, p)| CtorParamTag::from_field_type(&p.field_type))
            .collect();
        sigs.push(tags);
    }
    for i in 0..sigs.len() {
        for j in (i + 1)..sigs.len() {
            if sigs[i] == sigs[j] {
                return false;
            }
        }
    }
    true
}

fn collect_used_locals_skip_dropped_expr(
    e: &IrExpr,
    dropped: &DroppedParamsMap,
    used: &mut HashSet<LocalVar>,
) {
    match e {
        IrExpr::Local(lv, _) | IrExpr::PostIncLocal { var: lv, .. } => {
            used.insert(*lv);
        }
        IrExpr::Invoke {
            method,
            receiver,
            args,
            ..
        } => {
            if let Some(r) = receiver {
                collect_used_locals_skip_dropped_expr(r, dropped, used);
            }
            let dset = dropped.get(&(
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            ));
            for (idx, a) in args.iter().enumerate() {
                if dset.is_some_and(|s| s.contains(&idx)) {
                    continue;
                }
                collect_used_locals_skip_dropped_expr(a, dropped, used);
            }
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            let dset = dropped.get(&(class.clone(), "<init>".to_string(), ctor_desc.clone()));
            for (idx, a) in args.iter().enumerate() {
                if dset.is_some_and(|s| s.contains(&idx)) {
                    continue;
                }
                collect_used_locals_skip_dropped_expr(a, dropped, used);
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_used_locals_skip_dropped_expr(lhs, dropped, used);
            collect_used_locals_skip_dropped_expr(rhs, dropped, used);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            collect_used_locals_skip_dropped_expr(operand, dropped, used);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_used_locals_skip_dropped_expr(array, dropped, used);
            collect_used_locals_skip_dropped_expr(index, dropped, used);
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_used_locals_skip_dropped_expr(a, dropped, used);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_used_locals_skip_dropped_cond(cond, dropped, used);
            collect_used_locals_skip_dropped_expr(then_expr, dropped, used);
            collect_used_locals_skip_dropped_expr(else_expr, dropped, used);
        }
        _ => {}
    }
}

fn collect_used_locals_skip_dropped_stmt(
    s: &IrStmt,
    dropped: &DroppedParamsMap,
    used: &mut HashSet<LocalVar>,
) {
    match s {
        IrStmt::AssignLocal { dst, value } => {
            used.insert(*dst);
            collect_used_locals_skip_dropped_expr(value, dropped, used);
        }
        IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_used_locals_skip_dropped_expr(value, dropped, used),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_used_locals_skip_dropped_expr(array, dropped, used);
            collect_used_locals_skip_dropped_expr(index, dropped, used);
            collect_used_locals_skip_dropped_expr(value, dropped, used);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_used_locals_skip_dropped_expr(receiver, dropped, used);
            collect_used_locals_skip_dropped_expr(value, dropped, used);
        }
    }
}

fn collect_used_locals_skip_dropped_cond(
    c: &IrCondition,
    dropped: &DroppedParamsMap,
    used: &mut HashSet<LocalVar>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_used_locals_skip_dropped_expr(lhs, dropped, used);
            collect_used_locals_skip_dropped_expr(rhs, dropped, used);
        }
        IrCondition::IsNull { expr, .. } => {
            collect_used_locals_skip_dropped_expr(expr, dropped, used)
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_used_locals_skip_dropped_cond(a, dropped, used);
            collect_used_locals_skip_dropped_cond(b, dropped, used);
        }
    }
}

fn collect_used_locals_skip_dropped_term(
    t: &IrTerminator,
    dropped: &DroppedParamsMap,
    used: &mut HashSet<LocalVar>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => {
            collect_used_locals_skip_dropped_cond(cond, dropped, used)
        }
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_used_locals_skip_dropped_expr(expr, dropped, used),
        _ => {}
    }
}

/// Detects and strips Jagex's synthetic `catch (RuntimeException e)` error-wrapping handlers:
/// - 225–289: `signlink.reporterror("<id>, " + args + e.toString()); throw new RuntimeException();`
/// - 530–742: `throw WrappedException.wrap(e, "...");`
///
/// Only strips a handler when:
/// 1. The exception edge catches `java/lang/RuntimeException`,
/// 2. The handler block is ONLY entered via exception edges (never normal control flow),
/// 3. The entire handler subgraph unconditionally terminates in `Throw` (never rejoins normal code),
/// 4. The handler calls `sign/signlink.reporterror` OR constructs/throws a `RuntimeException`
///    wrapping a `StringBuffer`/`StringBuilder` trace message.
fn strip_exception_tracing(method: &mut IrMethod, hierarchy: &ClassHierarchy) -> bool {
    let block_map: HashMap<u32, &IrBlock> = method.blocks.iter().map(|b| (b.id, b)).collect();

    // Collect all normal-flow branch targets
    let mut normal_targets: HashSet<u32> = HashSet::new();
    normal_targets.insert(method.blocks[0].id);
    for b in &method.blocks {
        for s in b.terminator.successors() {
            normal_targets.insert(s);
        }
    }

    // Collect candidate RuntimeException handler entries
    let mut rt_handlers: BTreeSet<u32> = BTreeSet::new();
    for b in &method.blocks {
        for e in &b.exception_edges {
            if e.catch_type.as_deref() == Some("java/lang/RuntimeException") {
                rt_handlers.insert(e.handler_block);
            }
        }
    }

    let mut handlers_to_strip: HashSet<u32> = HashSet::new();
    for h in rt_handlers {
        if normal_targets.contains(&h) {
            continue;
        }
        if is_jagex_error_trace_handler(h, &block_map, hierarchy) {
            handlers_to_strip.insert(h);
        }
    }

    if handlers_to_strip.is_empty() {
        return false;
    }

    for b in &mut method.blocks {
        b.exception_edges
            .retain(|e| !handlers_to_strip.contains(&e.handler_block));
    }

    prune_unreachable_blocks(method);
    true
}

fn is_jagex_error_trace_handler(
    start: u32,
    block_map: &HashMap<u32, &IrBlock>,
    hierarchy: &ClassHierarchy,
) -> bool {
    let mut visited = HashSet::new();
    let mut stack = vec![start];
    let mut calls_reporterror = false;
    let mut builds_string_trace = false;
    let mut throws_runtime_ex = false;

    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        let Some(b) = block_map.get(&id) else {
            return false;
        };
        if !b.exception_edges.is_empty() {
            // Nested try/catch inside handler -> be conservative
            return false;
        }
        for s in &b.stmts {
            inspect_trace_stmt(
                s,
                hierarchy,
                &mut calls_reporterror,
                &mut builds_string_trace,
                &mut throws_runtime_ex,
            );
        }
        match &b.terminator {
            IrTerminator::Throw(e) => {
                inspect_trace_expr(
                    e,
                    hierarchy,
                    &mut calls_reporterror,
                    &mut builds_string_trace,
                    &mut throws_runtime_ex,
                );
                throws_runtime_ex = true;
            }
            IrTerminator::Return(_) => {
                // Returns normally instead of rethrowing -> real error handler, do NOT strip!
                return false;
            }
            IrTerminator::Goto(t) => stack.push(*t),
            IrTerminator::CondBranch {
                true_target,
                false_target,
                ..
            } => {
                stack.push(*true_target);
                stack.push(*false_target);
            }
            IrTerminator::Switch {
                cases,
                default_target,
                ..
            } => {
                for (_, t) in cases {
                    stack.push(*t);
                }
                stack.push(*default_target);
            }
            IrTerminator::Unreachable => {}
        }
        // Sanity limit so we never mistake a huge legitimate handler for a trace wrapper.
        // Note: methods with 12-18 reference params have ~40-60 blocks in their `arg == null ? "null" : "{...}"`
        // trace builder BEFORE `fold_ternary_diamonds` runs, so allow up to 256 blocks.
        if visited.len() > 256 {
            return false;
        }
    }

    throws_runtime_ex && (calls_reporterror || builds_string_trace)
}

fn inspect_trace_expr(
    e: &IrExpr,
    hierarchy: &ClassHierarchy,
    calls_reporterror: &mut bool,
    builds_string_trace: &mut bool,
    throws_runtime_ex: &mut bool,
) {
    match e {
        IrExpr::Invoke {
            method,
            receiver,
            args,
            ret_ty,
            ..
        } => {
            if method.owner == "sign/signlink" && method.name == "reporterror" {
                *calls_reporterror = true;
            }
            if matches!(
                method.owner.as_str(),
                "java/lang/StringBuffer" | "java/lang/StringBuilder"
            ) {
                *builds_string_trace = true;
            }
            // Jagex 0-arg error trace wrappers pass a plain string constant like `"rc.run()"` or
            // `"rc.getAppletContext()"` (or in ZKM 660-699 clients, an entry from the class's
            // decrypted static `String[]` table) directly to a static `RuntimeException` wrapper
            // method (`WrappedException.wrap(Throwable, String)`) without constructing a
            // `StringBuffer`.
            if receiver.is_none()
                && let IrType::Ref(rc) = ret_ty
                && (rc == "java/lang/RuntimeException"
                    || hierarchy.is_subclass(rc, "java/lang/RuntimeException"))
                && (args.iter().any(
                    |a| matches!(a, IrExpr::StringConst(s) if s.contains('(') && s.ends_with(')')),
                ) || (method
                    .descriptor
                    .starts_with("(Ljava/lang/Throwable;Ljava/lang/String;)")
                    && args.iter().any(|a| {
                        matches!(
                            a,
                            IrExpr::ArrayLoad { array, .. }
                                if matches!(array.as_ref(), IrExpr::GetStatic { field: f, .. } if f.descriptor == "[Ljava/lang/String;")
                        )
                    })))
            {
                *builds_string_trace = true;
            }
            if let Some(r) = receiver {
                inspect_trace_expr(
                    r,
                    hierarchy,
                    calls_reporterror,
                    builds_string_trace,
                    throws_runtime_ex,
                );
            }
            for a in args {
                inspect_trace_expr(
                    a,
                    hierarchy,
                    calls_reporterror,
                    builds_string_trace,
                    throws_runtime_ex,
                );
            }
        }
        IrExpr::NewExternal { class, args, .. } => {
            if class == "java/lang/RuntimeException" {
                *throws_runtime_ex = true;
            }
            if matches!(
                class.as_str(),
                "java/lang/StringBuffer" | "java/lang/StringBuilder"
            ) {
                *builds_string_trace = true;
            }
            for a in args {
                inspect_trace_expr(
                    a,
                    hierarchy,
                    calls_reporterror,
                    builds_string_trace,
                    throws_runtime_ex,
                );
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            inspect_trace_expr(
                lhs,
                hierarchy,
                calls_reporterror,
                builds_string_trace,
                throws_runtime_ex,
            );
            inspect_trace_expr(
                rhs,
                hierarchy,
                calls_reporterror,
                builds_string_trace,
                throws_runtime_ex,
            );
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::GetField {
            receiver: operand, ..
        } => {
            inspect_trace_expr(
                operand,
                hierarchy,
                calls_reporterror,
                builds_string_trace,
                throws_runtime_ex,
            );
        }
        _ => {}
    }
}

fn inspect_trace_stmt(
    s: &IrStmt,
    hierarchy: &ClassHierarchy,
    calls_reporterror: &mut bool,
    builds_string_trace: &mut bool,
    throws_runtime_ex: &mut bool,
) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::PutStatic { value, .. } => {
            inspect_trace_expr(
                value,
                hierarchy,
                calls_reporterror,
                builds_string_trace,
                throws_runtime_ex,
            );
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            inspect_trace_expr(
                receiver,
                hierarchy,
                calls_reporterror,
                builds_string_trace,
                throws_runtime_ex,
            );
            inspect_trace_expr(
                value,
                hierarchy,
                calls_reporterror,
                builds_string_trace,
                throws_runtime_ex,
            );
        }
        _ => {}
    }
}

/// Replaces reads of proven-zero ZKM flow-obfuscation flags with `0`, propagates constant-zero
/// shadow locals, folds constant conditional branches, and removes dead blocks.
fn fold_zkm_flow_flags(method: &mut IrMethod, flow_flags: &BTreeSet<StaticFieldKey>) {
    // Locals copied from a flag are found by their `GetStatic`, so before it becomes `0`.
    let zero_locals = find_constant_zero_locals(method, flow_flags);

    // Replace all GetStatic of flow flags with IntConst(0)
    if !flow_flags.is_empty() {
        for b in &mut method.blocks {
            for s in &mut b.stmts {
                rewrite_stmt_exprs(s, &mut |e| replace_flow_flags_expr(e, flow_flags));
            }
            rewrite_term_exprs(&mut b.terminator, &mut |e| {
                replace_flow_flags_expr(e, flow_flags)
            });
        }
    }

    // Substitute the locals that only ever hold 0 (typical ZKM `int varN = dc.O;`) with 0
    // everywhere, removing the dead assignments.
    if !zero_locals.is_empty() {
        for b in &mut method.blocks {
            b.stmts.retain(
                |s| !matches!(s, IrStmt::AssignLocal { dst, .. } if zero_locals.contains(dst)),
            );
            for s in &mut b.stmts {
                rewrite_stmt_exprs(s, &mut |e| replace_zero_locals_expr(e, &zero_locals));
            }
            rewrite_term_exprs(&mut b.terminator, &mut |e| {
                replace_zero_locals_expr(e, &zero_locals)
            });
        }
    }

    // Fold constant conditional branches
    let empty_fields = BTreeSet::new();
    let empty_locals = HashSet::new();
    let stack = StackSources::new(method);
    let folded: Vec<Option<u32>> = method
        .blocks
        .iter()
        .map(|b| {
            let IrTerminator::CondBranch {
                cond,
                true_target,
                false_target,
            } = &b.terminator
            else {
                return None;
            };
            let resolved = stack.resolve(b.id, cond);
            let cond = resolved.as_ref().unwrap_or(cond);
            let val = eval_const_cond(cond, &empty_fields, &empty_locals)?;
            Some(if val { *true_target } else { *false_target })
        })
        .collect();
    drop(stack);
    for (b, target) in method.blocks.iter_mut().zip(folded) {
        if let Some(target) = target {
            b.terminator = IrTerminator::Goto(target);
        }
    }

    prune_unreachable_blocks(method);
}

fn replace_flow_flags_expr(e: &mut IrExpr, flow_flags: &BTreeSet<StaticFieldKey>) {
    if let IrExpr::GetStatic { field, .. } = e
        && flow_flags.contains(&(
            field.owner.clone(),
            field.name.clone(),
            field.descriptor.clone(),
        ))
    {
        *e = IrExpr::IntConst(0);
    }
}

fn replace_zero_locals_expr(e: &mut IrExpr, zero_locals: &HashSet<LocalVar>) {
    if let IrExpr::Local(lv, _) = e
        && zero_locals.contains(lv)
    {
        *e = IrExpr::IntConst(0);
    }
}

fn prune_unreachable_blocks(method: &mut IrMethod) {
    if method.blocks.is_empty() {
        return;
    }
    let block_map: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    queue.push_back(method.blocks[0].id);

    while let Some(id) = queue.pop_front() {
        if !visited.insert(id) {
            continue;
        }
        let Some(&idx) = block_map.get(&id) else {
            continue;
        };
        let b = &method.blocks[idx];
        for s in b.terminator.successors() {
            queue.push_back(s);
        }
        for e in &b.exception_edges {
            queue.push_back(e.handler_block);
        }
    }

    method.blocks.retain(|b| visited.contains(&b.id));
    // Re-sync `is_handler_entry` flag: only blocks still targeted by an exception edge are handler entries
    let mut active_handlers: HashSet<u32> = HashSet::new();
    for b in &method.blocks {
        for e in &b.exception_edges {
            active_handlers.insert(e.handler_block);
        }
    }
    for b in &mut method.blocks {
        if !active_handlers.contains(&b.id) {
            b.is_handler_entry = false;
            b.handler_catch_type = None;
        }
    }
}

/// Simplifies the CFG:
/// - Collapses `CondBranch` where `true_target == false_target` into `Goto`
/// - Forwards jumps through empty `Goto` trampoline blocks
/// - Merges linear chains `A -> B` where `A` ends in `Goto(B)`, `B` has unique predecessor `A`,
///   and `A.exception_edges == B.exception_edges`.
fn simplify_cfg(method: &mut IrMethod) {
    if method.blocks.is_empty() {
        return;
    }

    let max_iters = method.blocks.len().saturating_mul(4).saturating_add(32);
    for _ in 0..max_iters {
        let mut changed = false;

        // 1. CondBranch with identical targets -> Goto
        for b in &mut method.blocks {
            if let IrTerminator::CondBranch {
                true_target,
                false_target,
                ..
            } = &b.terminator
                && true_target == false_target
            {
                b.terminator = IrTerminator::Goto(*true_target);
                changed = true;
            }
        }

        // 2. Empty Goto trampoline forwarding
        let entry_id = method.blocks[0].id;
        let mut trampolines: HashMap<u32, u32> = HashMap::new();
        for b in &method.blocks {
            if b.id != entry_id
                && !b.is_handler_entry
                && b.stmts.is_empty()
                && let IrTerminator::Goto(target) = b.terminator
                && target != b.id
            {
                trampolines.insert(b.id, target);
            }
        }
        if !trampolines.is_empty() {
            let resolve = |mut id: u32| -> u32 {
                let mut hops = 0;
                while let Some(&next) = trampolines.get(&id) {
                    if hops > 64 || next == id {
                        break;
                    }
                    id = next;
                    hops += 1;
                }
                id
            };
            for b in &mut method.blocks {
                match &mut b.terminator {
                    IrTerminator::Goto(t) => {
                        let r = resolve(*t);
                        if r != *t {
                            *t = r;
                            changed = true;
                        }
                    }
                    IrTerminator::CondBranch {
                        true_target,
                        false_target,
                        ..
                    } => {
                        let rt = resolve(*true_target);
                        let rf = resolve(*false_target);
                        if rt != *true_target || rf != *false_target {
                            *true_target = rt;
                            *false_target = rf;
                            changed = true;
                        }
                    }
                    IrTerminator::Switch {
                        cases,
                        default_target,
                        ..
                    } => {
                        for (_, t) in cases.iter_mut() {
                            let r = resolve(*t);
                            if r != *t {
                                *t = r;
                                changed = true;
                            }
                        }
                        let rd = resolve(*default_target);
                        if rd != *default_target {
                            *default_target = rd;
                            changed = true;
                        }
                    }
                    _ => {}
                }
            }
        }

        prune_unreachable_blocks(method);

        // 3. Merge ALL linear chains A -> B in O(N)
        let mut pred_counts: HashMap<u32, usize> = HashMap::new();
        for b in &method.blocks {
            for s in b.terminator.successors() {
                *pred_counts.entry(s).or_default() += 1;
            }
            for e in &b.exception_edges {
                *pred_counts.entry(e.handler_block).or_default() += 1;
            }
        }

        let entry_id = method.blocks[0].id;
        let id_to_idx: HashMap<u32, usize> = method
            .blocks
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id, i))
            .collect();
        let mut absorbed = vec![false; method.blocks.len()];
        let mut merged_any = false;

        for i in 0..method.blocks.len() {
            if absorbed[i] {
                continue;
            }
            while let IrTerminator::Goto(target) = method.blocks[i].terminator {
                if target == method.blocks[i].id
                    || target == entry_id
                    || pred_counts.get(&target).copied().unwrap_or(0) != 1
                {
                    break;
                }
                let Some(&j) = id_to_idx.get(&target) else {
                    break;
                };
                if j == i || absorbed[j] {
                    break;
                }
                if method.blocks[j].is_handler_entry
                    || method.blocks[i].exception_edges != method.blocks[j].exception_edges
                {
                    break;
                }
                let b_stmts = std::mem::take(&mut method.blocks[j].stmts);
                let b_term =
                    std::mem::replace(&mut method.blocks[j].terminator, IrTerminator::Unreachable);
                method.blocks[i].stmts.extend(b_stmts);
                method.blocks[i].terminator = b_term;
                absorbed[j] = true;
                merged_any = true;
                changed = true;
            }
        }

        if merged_any {
            let mut keep_idx = 0usize;
            method.blocks.retain(|_| {
                let keep = !absorbed[keep_idx];
                keep_idx += 1;
                keep
            });
        }

        if !changed {
            break;
        }
    }
}

/// Strips `javac`'s self-loop catch-all exception edges on `synchronized` handler entry blocks.
///
/// `javac` compiles `synchronized (lock) { ... }` with an exception-table range covering
/// `[try_start .. handler_monitorexit]` which includes the catch-all handler block `H` itself
/// (`H -> H`). In JS, local/temp assignment and `monitorExit` never throw, and that self-edge
/// creates a fake cycle that prevents `lazarus-cfg` from structuring async `synchronized` methods
/// and prevents `strip_monitors` from recognizing multi-block rethrow handlers on sync methods.
pub fn clean_sync_self_exception_edges(method: &mut IrMethod) -> bool {
    let mut changed = false;
    for b in &mut method.blocks {
        if !b.is_handler_entry || b.handler_catch_type.is_some() {
            continue;
        }
        let has_self_edge = b
            .exception_edges
            .iter()
            .any(|e| e.handler_block == b.id && e.catch_type.is_none());
        if !has_self_edge {
            continue;
        }
        let non_throwing_handler =
            matches!(b.terminator, IrTerminator::Goto(_) | IrTerminator::Throw(_))
                && b.stmts.iter().all(|s| match s {
                    IrStmt::MonitorExit(e) => matches!(
                        e,
                        IrExpr::Local(_, _)
                            | IrExpr::Temp(_, _)
                            | IrExpr::StackReg(_, _)
                            | IrExpr::This(_)
                    ),
                    IrStmt::AssignLocal { value, .. }
                    | IrStmt::AssignTemp { value, .. }
                    | IrStmt::AssignStackReg { value, .. } => matches!(
                        value,
                        IrExpr::Local(_, _)
                            | IrExpr::Temp(_, _)
                            | IrExpr::StackReg(_, _)
                            | IrExpr::This(_)
                    ),
                    _ => false,
                });
        if non_throwing_handler {
            b.exception_edges
                .retain(|e| !(e.handler_block == b.id && e.catch_type.is_none()));
            changed = true;
        }
    }

    // Also strip redundant catch-all exception edges on non-throwing `MonitorExit` return tails
    // (`B: monitorExit(lock); goto R;` where `R: return ...;` has empty `exception_edges`).
    // `javac` emits these inside `synchronized` methods with `try { ... return x; } catch { ... }`;
    // in JS `monitorExit` never throws, and stripping the redundant edge lets `B` merge with `R`
    // into a clean terminal-only return block.
    let pure_return_blocks: HashSet<u32> = method
        .blocks
        .iter()
        .filter(|b| {
            b.exception_edges.is_empty()
                && b.stmts.is_empty()
                && matches!(b.terminator, IrTerminator::Return(_))
        })
        .map(|b| b.id)
        .collect();
    if !pure_return_blocks.is_empty() {
        for b in &mut method.blocks {
            if !b.is_handler_entry
                && b.exception_edges.len() == 1
                && b.exception_edges[0].catch_type.is_none()
                && let IrTerminator::Goto(t) = b.terminator
                && pure_return_blocks.contains(&t)
                && !b.stmts.is_empty()
                && b.stmts.iter().all(|s| match s {
                    IrStmt::MonitorExit(e) => matches!(
                        e,
                        IrExpr::Local(_, _)
                            | IrExpr::Temp(_, _)
                            | IrExpr::StackReg(_, _)
                            | IrExpr::This(_)
                    ),
                    IrStmt::AssignLocal { value, .. }
                    | IrStmt::AssignTemp { value, .. }
                    | IrStmt::AssignStackReg { value, .. } => !expr_has_side_effect(value),
                    _ => false,
                })
            {
                b.exception_edges.clear();
                changed = true;
            }
        }
    }

    if changed {
        simplify_cfg(method);
    }
    changed
}

fn jdk_exception_superclass(cls: &str) -> Option<&'static str> {
    match cls {
        "java/lang/Exception" | "java/lang/Error" => Some("java/lang/Throwable"),
        "java/lang/RuntimeException"
        | "java/io/IOException"
        | "java/lang/InterruptedException"
        | "java/lang/ClassNotFoundException"
        | "java/lang/NoSuchMethodException"
        | "java/lang/NoSuchFieldException"
        | "java/lang/InstantiationException"
        | "java/lang/IllegalAccessException"
        | "java/lang/CloneNotSupportedException"
        | "java/lang/reflect/InvocationTargetException"
        | "java/net/URISyntaxException"
        | "java/awt/AWTException"
        | "java/security/GeneralSecurityException"
        | "java/util/concurrent/ExecutionException"
        | "java/util/concurrent/TimeoutException"
        | "java/util/zip/DataFormatException"
        | "javax/sound/sampled/LineUnavailableException"
        | "javax/sound/midi/MidiUnavailableException"
        | "javax/sound/midi/InvalidMidiDataException" => Some("java/lang/Exception"),
        "java/security/NoSuchAlgorithmException"
        | "java/security/InvalidKeyException"
        | "java/security/KeyManagementException"
        | "java/security/SignatureException" => Some("java/security/GeneralSecurityException"),
        "java/io/EOFException"
        | "java/io/FileNotFoundException"
        | "java/io/UnsupportedEncodingException"
        | "java/io/SyncFailedException"
        | "java/io/InterruptedIOException"
        | "java/net/SocketException"
        | "java/net/MalformedURLException"
        | "java/net/UnknownHostException"
        | "java/net/ProtocolException"
        | "java/util/zip/ZipException" => Some("java/io/IOException"),
        "java/net/SocketTimeoutException" => Some("java/io/InterruptedIOException"),
        "java/net/ConnectException" | "java/net/BindException" => Some("java/net/SocketException"),
        "java/lang/NullPointerException"
        | "java/lang/IllegalArgumentException"
        | "java/lang/IllegalStateException"
        | "java/lang/IndexOutOfBoundsException"
        | "java/lang/SecurityException"
        | "java/lang/UnsupportedOperationException"
        | "java/lang/ClassCastException"
        | "java/lang/ArithmeticException"
        | "java/lang/NegativeArraySizeException"
        | "java/lang/ArrayStoreException"
        | "java/util/NoSuchElementException"
        | "java/util/ConcurrentModificationException" => Some("java/lang/RuntimeException"),
        "java/lang/NumberFormatException" => Some("java/lang/IllegalArgumentException"),
        "java/awt/HeadlessException" => Some("java/lang/UnsupportedOperationException"),
        "java/lang/ArrayIndexOutOfBoundsException"
        | "java/lang/StringIndexOutOfBoundsException" => {
            Some("java/lang/IndexOutOfBoundsException")
        }
        "java/lang/LinkageError"
        | "java/lang/VirtualMachineError"
        | "java/lang/ThreadDeath"
        | "java/lang/AssertionError" => Some("java/lang/Error"),
        "java/lang/UnsatisfiedLinkError"
        | "java/lang/NoClassDefFoundError"
        | "java/lang/NoSuchMethodError"
        | "java/lang/NoSuchFieldError"
        | "java/lang/IncompatibleClassChangeError"
        | "java/lang/AbstractMethodError"
        | "java/lang/ExceptionInInitializerError"
        | "java/lang/VerifyError" => Some("java/lang/LinkageError"),
        "java/lang/OutOfMemoryError" | "java/lang/StackOverflowError" => {
            Some("java/lang/VirtualMachineError")
        }
        _ => None,
    }
}

fn exception_is_subclass_opt(sub: &str, sup: &str, hierarchy: Option<&ClassHierarchy>) -> bool {
    if sub == sup || sup == "java/lang/Throwable" || sup == "java/lang/Object" {
        return true;
    }
    let mut cur = Some(sub);
    let mut steps = 0;
    while let Some(c) = cur {
        if c == sup {
            return true;
        }
        steps += 1;
        if steps > 32 {
            break;
        }
        cur = hierarchy
            .and_then(|h| h.superclass(c))
            .or_else(|| jdk_exception_superclass(c));
    }
    false
}

fn exception_is_subclass(sub: &str, sup: &str, hierarchy: &ClassHierarchy) -> bool {
    exception_is_subclass_opt(sub, sup, Some(hierarchy))
}

fn exception_known_to_throwable(cls: &str, hierarchy: &ClassHierarchy) -> bool {
    let mut cur = Some(cls);
    let mut steps = 0;
    while let Some(c) = cur {
        if c == "java/lang/Throwable" {
            return true;
        }
        steps += 1;
        if steps > 32 {
            break;
        }
        cur = hierarchy
            .superclass(c)
            .or_else(|| jdk_exception_superclass(c));
    }
    false
}

/// Returns true if an outer `catch (outer)` handler catches every exception type that `inner`
/// would catch, using `hierarchy` (when supplied) plus the built-in JDK exception hierarchy.
pub fn catch_type_covers_opt(
    outer: Option<&str>,
    inner: Option<&str>,
    hierarchy: Option<&ClassHierarchy>,
) -> bool {
    match (outer, inner) {
        (None | Some("java/lang/Throwable"), _) => true,
        (Some(_), None | Some("java/lang/Throwable")) => false,
        (Some(o), Some(i)) => exception_is_subclass_opt(i, o, hierarchy),
    }
}

fn catch_type_covers(outer: Option<&str>, inner: Option<&str>, hierarchy: &ClassHierarchy) -> bool {
    catch_type_covers_opt(outer, inner, Some(hierarchy))
}

fn catch_types_disjoint(a: Option<&str>, b: Option<&str>, hierarchy: &ClassHierarchy) -> bool {
    match (a, b) {
        (Some(ca), Some(cb)) => {
            ca != cb
                && exception_known_to_throwable(ca, hierarchy)
                && exception_known_to_throwable(cb, hierarchy)
                && !exception_is_subclass(ca, cb, hierarchy)
                && !exception_is_subclass(cb, ca, hierarchy)
        }
        _ => false,
    }
}

/// Drops redundant exception edges on a block:
/// 1. Any later edge completely shadowed by an earlier edge (the JVM picks the first match).
/// 2. Any earlier edge subsumed by a later broader edge targeting the exact same `handler_block`,
///    provided no intervening edge overlaps its catch type (e.g. `[RuntimeException -> H,
///    Throwable -> H]` or `[SubRuntime -> H, RuntimeException -> H]` produced by ZKM).
fn strip_shadowed_exception_edges(method: &mut IrMethod, hierarchy: &ClassHierarchy) -> bool {
    let mut changed = false;
    for b in &mut method.blocks {
        if b.exception_edges.len() < 2 {
            continue;
        }
        let mut kept: Vec<crate::types::BlockExceptionEdge> =
            Vec::with_capacity(b.exception_edges.len());
        for edge in &b.exception_edges {
            let shadowed = kept.iter().any(|prev| {
                catch_type_covers(
                    prev.catch_type.as_deref(),
                    edge.catch_type.as_deref(),
                    hierarchy,
                )
            });
            if shadowed {
                changed = true;
            } else {
                kept.push(edge.clone());
            }
        }
        // Drop earlier narrower edges absorbed by a later broader edge to the same handler.
        let mut compacted: Vec<crate::types::BlockExceptionEdge> = Vec::with_capacity(kept.len());
        for i in 0..kept.len() {
            let e = &kept[i];
            let mut absorbed = false;
            for j in (i + 1)..kept.len() {
                let later = &kept[j];
                if later.handler_block == e.handler_block
                    && catch_type_covers(
                        later.catch_type.as_deref(),
                        e.catch_type.as_deref(),
                        hierarchy,
                    )
                {
                    absorbed = true;
                    break;
                }
                if !catch_types_disjoint(
                    e.catch_type.as_deref(),
                    later.catch_type.as_deref(),
                    hierarchy,
                ) {
                    break;
                }
            }
            if absorbed {
                changed = true;
            } else {
                compacted.push(e.clone());
            }
        }
        if compacted.len() != b.exception_edges.len() {
            b.exception_edges = compacted;
        }
    }
    if changed {
        prune_unreachable_blocks(method);
    }
    changed
}

/// Returns `Some(throw_block_id)` if `start_id` is a pure no-op rethrow handler (possibly spanning
/// a linear `Goto` chain, e.g. `var2 = $s0_r; goto H2;` -> `H2: throw var2;`) with no side effects.
/// The final `throw_block_id` may itself have exception edges (as in ZKM's overlapping `athrow`
/// chains, where rethrowing hands the exception directly to the enclosing handler).
fn pure_rethrow_terminal(start_id: u32, block_map: &HashMap<u32, &IrBlock>) -> Option<u32> {
    let s0_ref = StackReg {
        slot: 0,
        bucket: crate::types::TypeBucket::Ref,
    };
    let mut held_stack0 = true;
    let mut held_locals: HashSet<LocalVar> = HashSet::new();
    let mut held_temps: HashSet<u32> = HashSet::new();

    let is_held = |e: &IrExpr,
                   held_stack0: bool,
                   held_locals: &HashSet<LocalVar>,
                   held_temps: &HashSet<u32>|
     -> bool {
        match e {
            IrExpr::StackReg(r, _) => held_stack0 && *r == s0_ref,
            IrExpr::Local(lv, _) => held_locals.contains(lv),
            IrExpr::Temp(tid, _) => held_temps.contains(tid),
            _ => false,
        }
    };

    let mut visited: HashSet<u32> = HashSet::new();
    let mut cur = start_id;
    for _ in 0..8 {
        if !visited.insert(cur) {
            return None;
        }
        let b = block_map.get(&cur)?;
        for s in &b.stmts {
            match s {
                IrStmt::AssignLocal { dst, value } => {
                    if is_held(value, held_stack0, &held_locals, &held_temps) {
                        held_locals.insert(*dst);
                    } else {
                        return None;
                    }
                }
                IrStmt::AssignTemp { id, value, .. } => {
                    if is_held(value, held_stack0, &held_locals, &held_temps) {
                        held_temps.insert(*id);
                    } else {
                        return None;
                    }
                }
                IrStmt::AssignStackReg { reg, value, .. } => {
                    if *reg == s0_ref && is_held(value, held_stack0, &held_locals, &held_temps) {
                        held_stack0 = true;
                    } else {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        match &b.terminator {
            IrTerminator::Throw(e) => {
                return is_held(e, held_stack0, &held_locals, &held_temps).then_some(cur);
            }
            IrTerminator::Goto(next) => {
                cur = *next;
            }
            _ => return None,
        }
    }
    None
}

enum RethrowDest {
    /// Every exception matching the incoming catch type is immediately caught by `target`.
    Redirect(u32),
    /// Rethrow handler whose throw block dispatches matching exceptions to a sequence of edges;
    /// `fully_caught` is true if every exception matching the incoming catch type is caught by
    /// one of the spliced edges (otherwise unmatched subtypes escape).
    Splice {
        edges: Vec<crate::types::BlockExceptionEdge>,
        fully_caught: bool,
    },
    /// Every exception matching the incoming catch type escapes the handler back to the caller.
    Escapes,
    /// Partial catch-type overlap or cycle; preserve the original edge conservatively.
    Keep,
}

fn resolve_rethrow_dest(
    handler_block: u32,
    catch_type: Option<&str>,
    rethrow_terminals: &HashMap<u32, u32>,
    block_map: &HashMap<u32, &IrBlock>,
    hierarchy: &ClassHierarchy,
) -> RethrowDest {
    let mut cur = handler_block;
    let mut visited: HashSet<u32> = HashSet::new();
    let mut hopped = false;
    for _ in 0..32 {
        let Some(&throw_block_id) = rethrow_terminals.get(&cur) else {
            return if hopped {
                RethrowDest::Redirect(cur)
            } else {
                RethrowDest::Keep
            };
        };
        if !visited.insert(cur) {
            return RethrowDest::Keep;
        }
        let Some(tb) = block_map.get(&throw_block_id) else {
            return RethrowDest::Keep;
        };
        let mut spliced: Vec<crate::types::BlockExceptionEdge> = Vec::new();
        let mut fully_caught = false;
        for he in &tb.exception_edges {
            if catch_type_covers(he.catch_type.as_deref(), catch_type, hierarchy) {
                spliced.push(crate::types::BlockExceptionEdge {
                    catch_type: catch_type.map(str::to_owned),
                    handler_block: he.handler_block,
                });
                fully_caught = true;
                break;
            }
            if catch_type_covers(catch_type, he.catch_type.as_deref(), hierarchy) {
                spliced.push(he.clone());
                continue;
            }
            if catch_types_disjoint(he.catch_type.as_deref(), catch_type, hierarchy) {
                continue;
            }
            return RethrowDest::Keep;
        }
        if spliced.is_empty() {
            return RethrowDest::Escapes;
        }
        if spliced.len() == 1 && fully_caught {
            hopped = true;
            cur = spliced[0].handler_block;
            continue;
        }
        return RethrowDest::Splice {
            edges: spliced,
            fully_caught,
        };
    }
    RethrowDest::Keep
}

/// Resolves and strips exception edges targeting pure no-op rethrow handlers (`catch (E ex) { throw ex; }`):
/// - Redirects chains of overlapping rethrow handlers directly to the enclosing non-rethrow handler
///   (e.g., ZKM's `athrow -> athrow -> ... -> error_wrapper` daisy-chains).
/// - Drops escaping rethrow edges whenever no later handler on the same block could catch `E`.
fn strip_noop_rethrow_handlers(method: &mut IrMethod, hierarchy: &ClassHierarchy) -> bool {
    if method.blocks.is_empty() {
        return false;
    }

    let mut rethrow_terminals: HashMap<u32, u32> = HashMap::new();
    let mut resolutions: Vec<(usize, Vec<RethrowDest>)> = Vec::new();
    {
        let block_map: HashMap<u32, &IrBlock> = method.blocks.iter().map(|b| (b.id, b)).collect();
        for b in &method.blocks {
            for e in &b.exception_edges {
                if !rethrow_terminals.contains_key(&e.handler_block)
                    && let Some(tb) = pure_rethrow_terminal(e.handler_block, &block_map)
                {
                    rethrow_terminals.insert(e.handler_block, tb);
                }
            }
        }
        if rethrow_terminals.is_empty() {
            return false;
        }
        for (idx, b) in method.blocks.iter().enumerate() {
            if b.exception_edges.is_empty() {
                continue;
            }
            let dests = b
                .exception_edges
                .iter()
                .map(|e| {
                    resolve_rethrow_dest(
                        e.handler_block,
                        e.catch_type.as_deref(),
                        &rethrow_terminals,
                        &block_map,
                        hierarchy,
                    )
                })
                .collect();
            resolutions.push((idx, dests));
        }
    }

    let mut changed = false;
    for (idx, dests) in resolutions {
        let b = &mut method.blocks[idx];
        // 1. Apply direct redirects (e.g., ZKM `athrow -> athrow -> outer_handler`) and
        //    splices (e.g., `synchronized`/`Exception` rethrow inside narrower outer handlers).
        let orig_edges = b.exception_edges.clone();
        let mut expanded: Vec<(crate::types::BlockExceptionEdge, bool)> =
            Vec::with_capacity(orig_edges.len());
        for (ei, (edge, dest)) in orig_edges.iter().zip(dests.iter()).enumerate() {
            match dest {
                RethrowDest::Redirect(target) => {
                    let mut e = edge.clone();
                    if e.handler_block != *target {
                        e.handler_block = *target;
                        changed = true;
                    }
                    expanded.push((e, false));
                }
                RethrowDest::Splice {
                    edges: spliced,
                    fully_caught,
                } => {
                    let later_disjoint = orig_edges[ei + 1..].iter().all(|later| {
                        catch_types_disjoint(
                            edge.catch_type.as_deref(),
                            later.catch_type.as_deref(),
                            hierarchy,
                        )
                    });
                    if *fully_caught || later_disjoint {
                        for se in spliced {
                            expanded.push((se.clone(), false));
                        }
                        changed = true;
                    } else {
                        expanded.push((edge.clone(), false));
                    }
                }
                RethrowDest::Escapes => {
                    expanded.push((edge.clone(), true));
                }
                RethrowDest::Keep => {
                    expanded.push((edge.clone(), false));
                }
            }
        }
        // 2. Deduplicate newly shadowed edges on this block before checking trailing escapes.
        let mut deduped: Vec<(crate::types::BlockExceptionEdge, bool)> =
            Vec::with_capacity(expanded.len());
        for (edge, escapes) in expanded {
            let shadowed = deduped.iter().any(|(prev, _)| {
                catch_type_covers(
                    prev.catch_type.as_deref(),
                    edge.catch_type.as_deref(),
                    hierarchy,
                )
            });
            if shadowed {
                changed = true;
            } else {
                deduped.push((edge, escapes));
            }
        }
        // 3. Walk back-to-front dropping escaping rethrow handlers not shadowed by later handlers.
        let mut kept: Vec<crate::types::BlockExceptionEdge> = Vec::with_capacity(deduped.len());
        for (edge, escapes) in deduped.into_iter().rev() {
            let can_strip = escapes
                && kept.iter().all(|later| {
                    catch_types_disjoint(
                        edge.catch_type.as_deref(),
                        later.catch_type.as_deref(),
                        hierarchy,
                    )
                });
            if can_strip {
                changed = true;
            } else {
                kept.push(edge);
            }
        }
        kept.reverse();
        if kept.len() != b.exception_edges.len()
            || kept
                .iter()
                .zip(b.exception_edges.iter())
                .any(|(a, c)| a.handler_block != c.handler_block || a.catch_type != c.catch_type)
        {
            b.exception_edges = kept;
        }
    }

    if changed {
        prune_unreachable_blocks(method);
    }
    changed
}

/// Removes JVM `monitorenter` / `monitorexit` statements (single-threaded JS has no JVM monitor
/// locks; `Object.wait`/`notify` continue to work via `JObjectOps`). Also strips trivial
/// `try { ... } catch (any) { monitorexit; throw ex; }` synchronized-block finally wrappers that
/// only existed to execute `monitorexit`, and cleans up newly exposed dead locals / stack spills.
pub fn strip_monitors(method: &mut IrMethod, hierarchy: &ClassHierarchy) {
    let mut changed = false;
    for b in &mut method.blocks {
        let before = b.stmts.len();
        b.stmts
            .retain(|s| !matches!(s, IrStmt::MonitorEnter(_) | IrStmt::MonitorExit(_)));
        if b.stmts.len() != before {
            changed = true;
        }
    }

    changed |= clean_sync_self_exception_edges(method);
    for _ in 0..32 {
        let mut step = false;
        step |= strip_shadowed_exception_edges(method, hierarchy);
        step |= strip_noop_rethrow_handlers(method, hierarchy);
        changed |= step;
        if !step {
            break;
        }
    }

    if changed {
        simplify_cfg(method);
        for _ in 0..4 {
            let mut step = false;
            step |= inline_single_use_temps(method);
            step |= inline_single_use_locals_and_stacks(method);
            if !step {
                break;
            }
            simplify_cfg(method);
        }
        prune_unused_assignments(method, hierarchy);
        if inline_single_use_temps(method) || inline_single_use_locals_and_stacks(method) {
            simplify_cfg(method);
            prune_unused_assignments(method, hierarchy);
        }
    }
}

/// Returns `true` when `ir` is javac's synthetic Java 1.4 `class$(String)` helper:
/// `try { return Class.forName(arg0); } catch (ClassNotFoundException e) { throw new NoClassDefFoundError(...); }`.
fn is_synthetic_class_for_name_helper(ir: &IrMethod) -> bool {
    if !ir.is_static || ir.descriptor != "(Ljava/lang/String;)Ljava/lang/Class;" {
        return false;
    }
    let mut saw_for_name = false;
    let mut clean = true;
    for b in &ir.blocks {
        for s in &b.stmts {
            match s {
                IrStmt::PutStatic { .. } | IrStmt::PutField { .. } | IrStmt::ArrayStore { .. } => {
                    return false;
                }
                _ => {}
            }
            for e in crate::temps::stmt_exprs(s) {
                crate::temps::visit_exprs_pub(e, &mut |x| match x {
                    IrExpr::GetStatic { .. }
                    | IrExpr::PostIncStatic { .. }
                    | IrExpr::GetField { .. }
                    | IrExpr::PostIncField { .. }
                    | IrExpr::NewObject { .. } => clean = false,
                    IrExpr::Invoke {
                        kind: InvokeKind::Static,
                        method,
                        receiver: None,
                        args,
                        ..
                    } if method.owner == "java/lang/Class"
                        && method.name == "forName"
                        && method.descriptor == "(Ljava/lang/String;)Ljava/lang/Class;"
                        && matches!(args.as_slice(), [IrExpr::Local(l, _)] if l.slot == 0) =>
                    {
                        saw_for_name = true;
                    }
                    IrExpr::Invoke { method, .. } => {
                        if !matches!(
                            method.owner.as_str(),
                            "java/lang/Class"
                                | "java/lang/Throwable"
                                | "java/lang/ClassNotFoundException"
                                | "java/lang/NoClassDefFoundError"
                        ) {
                            clean = false;
                        }
                    }
                    IrExpr::NewExternal { class, .. } => {
                        if class != "java/lang/NoClassDefFoundError" {
                            clean = false;
                        }
                    }
                    _ => {}
                });
            }
        }
        match &b.terminator {
            IrTerminator::Return(Some(e)) | IrTerminator::Throw(e) => {
                crate::temps::visit_exprs_pub(e, &mut |x| match x {
                    IrExpr::GetStatic { .. }
                    | IrExpr::PostIncStatic { .. }
                    | IrExpr::GetField { .. }
                    | IrExpr::PostIncField { .. }
                    | IrExpr::NewObject { .. } => clean = false,
                    IrExpr::Invoke {
                        kind: InvokeKind::Static,
                        method,
                        receiver: None,
                        args,
                        ..
                    } if method.owner == "java/lang/Class"
                        && method.name == "forName"
                        && method.descriptor == "(Ljava/lang/String;)Ljava/lang/Class;"
                        && matches!(args.as_slice(), [IrExpr::Local(l, _)] if l.slot == 0) =>
                    {
                        saw_for_name = true;
                    }
                    IrExpr::Invoke { method, .. } => {
                        if !matches!(
                            method.owner.as_str(),
                            "java/lang/Class"
                                | "java/lang/Throwable"
                                | "java/lang/ClassNotFoundException"
                                | "java/lang/NoClassDefFoundError"
                        ) {
                            clean = false;
                        }
                    }
                    IrExpr::NewExternal { class, .. } => {
                        if class != "java/lang/NoClassDefFoundError" {
                            clean = false;
                        }
                    }
                    _ => {}
                });
            }
            _ => {}
        }
    }
    saw_for_name && clean
}

/// Removes dead Java 1.4 `if (class$Self == null) class$Self = class$("Self");` guards left behind
/// after `strip_monitors` deletes `synchronized (Self.class)`.
///
/// Only strips a static `Ljava/lang/Class;` field `F` when:
/// 1. Every read of `F` in the program is the `IsNull` check of a guard whose null-branch writes
///    `F = class$(ir.class_name)` (the executing class itself, already initialized/initializing,
///    so `Class.forName` is a pure no-op that cannot throw or trigger another `<clinit>`).
/// 2. Every write to `F` in the program is either that guard write or a `PutStatic(F, Null)` clear.
///
/// Returns the set of stripped `StaticFieldKey`s so callers can mark them dead.
pub fn strip_dead_class_literal_caches(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) -> HashSet<StaticFieldKey> {
    let mut class_for_name_helpers: HashSet<MethodKey> = HashSet::new();
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            if is_synthetic_class_for_name_helper(ir) {
                class_for_name_helpers.insert((
                    cf.this_class.clone(),
                    ir.method_name.clone(),
                    ir.descriptor.clone(),
                ));
            }
        }
    }
    if class_for_name_helpers.is_empty() {
        return HashSet::new();
    }

    // (ci, mi, cond_bi, null_block_id, non_null_block_id_opt, merge_block_id)
    let mut guard_sites: HashMap<
        StaticFieldKey,
        Vec<(usize, usize, usize, u32, Option<u32>, u32)>,
    > = HashMap::new();
    let mut guard_cond_locs: HashSet<(usize, usize, usize)> = HashSet::new();
    let mut guard_put_locs: HashSet<(usize, usize, u32)> = HashSet::new();
    let mut guard_dead_read_locs: HashSet<(usize, usize, u32)> = HashSet::new();

    for (ci, irs) in lifted_by_class.iter().enumerate() {
        for (mi, ir) in irs.iter().enumerate() {
            let self_binary_name = ir.class_name.replace('/', ".");
            let block_by_id: HashMap<u32, &IrBlock> = ir.blocks.iter().map(|b| (b.id, b)).collect();
            let mut pred_counts: HashMap<u32, usize> = HashMap::new();
            for b in &ir.blocks {
                for s in b.terminator.successors() {
                    *pred_counts.entry(s).or_default() += 1;
                }
                for e in &b.exception_edges {
                    *pred_counts.entry(e.handler_block).or_default() += 1;
                }
            }
            for (bi, b) in ir.blocks.iter().enumerate() {
                let IrTerminator::CondBranch {
                    cond:
                        IrCondition::IsNull {
                            expr: IrExpr::GetStatic { field, .. },
                            is_null,
                        },
                    true_target,
                    false_target,
                } = &b.terminator
                else {
                    continue;
                };
                if field.descriptor != "Ljava/lang/Class;" {
                    continue;
                }
                let (null_target, non_null_target) = if *is_null {
                    (*true_target, *false_target)
                } else {
                    (*false_target, *true_target)
                };
                if pred_counts.get(&null_target).copied().unwrap_or(0) != 1 {
                    continue;
                }
                let Some(b_null) = block_by_id.get(&null_target) else {
                    continue;
                };
                let IrTerminator::Goto(merge) = b_null.terminator else {
                    continue;
                };
                let fk_cond = (
                    hierarchy
                        .declaring_field_owner(field)
                        .unwrap_or(&field.owner)
                        .to_string(),
                    field.name.clone(),
                    field.descriptor.clone(),
                );
                let is_dead_self_read = |s: &IrStmt| match s {
                    IrStmt::Expr(IrExpr::GetStatic { field: rf, .. }) => {
                        let fk_r = (
                            hierarchy
                                .declaring_field_owner(rf)
                                .unwrap_or(&rf.owner)
                                .to_string(),
                            rf.name.clone(),
                            rf.descriptor.clone(),
                        );
                        fk_r == fk_cond
                    }
                    _ => false,
                };
                // Ignore any trailing dead `Expr(GetStatic(F))` left after `strip_monitors`
                // pruned the `dup`/`astore`/`monitorenter` consumer of `F`.
                let mut core_end = b_null.stmts.len();
                while core_end > 0 && is_dead_self_read(&b_null.stmts[core_end - 1]) {
                    core_end -= 1;
                }
                let (put_field, invoke_expr) = match &b_null.stmts[..core_end] {
                    [IrStmt::PutStatic { field: pf, value }] => (pf, value),
                    [
                        IrStmt::AssignTemp { id, value, .. },
                        IrStmt::PutStatic {
                            field: pf,
                            value: IrExpr::Temp(tid, _),
                        },
                    ] if id == tid => (pf, value),
                    _ => continue,
                };
                let IrExpr::Invoke {
                    kind: InvokeKind::Static,
                    method: helper,
                    receiver: None,
                    args,
                    ..
                } = invoke_expr
                else {
                    continue;
                };
                let fk_put = (
                    hierarchy
                        .declaring_field_owner(put_field)
                        .unwrap_or(&put_field.owner)
                        .to_string(),
                    put_field.name.clone(),
                    put_field.descriptor.clone(),
                );
                if fk_cond != fk_put {
                    continue;
                }
                let non_null_dead_block = if non_null_target == merge {
                    None
                } else if pred_counts.get(&non_null_target).copied().unwrap_or(0) == 1
                    && let Some(bn) = block_by_id.get(&non_null_target)
                    && matches!(bn.terminator, IrTerminator::Goto(t) if t == merge)
                    && bn.stmts.iter().all(is_dead_self_read)
                {
                    Some(non_null_target)
                } else {
                    continue;
                };
                if !class_for_name_helpers.contains(&(
                    helper.owner.clone(),
                    helper.name.clone(),
                    helper.descriptor.clone(),
                )) {
                    continue;
                }
                if !matches!(args.as_slice(), [IrExpr::StringConst(s)] if *s == self_binary_name) {
                    continue;
                }
                guard_sites.entry(fk_cond).or_default().push((
                    ci,
                    mi,
                    bi,
                    null_target,
                    non_null_dead_block,
                    merge,
                ));
                guard_cond_locs.insert((ci, mi, bi));
                guard_put_locs.insert((ci, mi, null_target));
                guard_dead_read_locs.insert((ci, mi, null_target));
                if let Some(nn) = non_null_dead_block {
                    guard_dead_read_locs.insert((ci, mi, nn));
                }
            }
        }
    }

    if guard_sites.is_empty() {
        return HashSet::new();
    }

    // Disqualify any candidate field that has ANY read or non-null write outside matched guards.
    let mut disqualified: HashSet<StaticFieldKey> = HashSet::new();
    for (ci, irs) in lifted_by_class.iter().enumerate() {
        for (mi, ir) in irs.iter().enumerate() {
            for (bi, b) in ir.blocks.iter().enumerate() {
                let in_dead_read_block = guard_dead_read_locs.contains(&(ci, mi, b.id));
                for st in &b.stmts {
                    if let IrStmt::PutStatic { field, value } = st {
                        let fk = (
                            hierarchy
                                .declaring_field_owner(field)
                                .unwrap_or(&field.owner)
                                .to_string(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        );
                        if guard_sites.contains_key(&fk) {
                            let is_guard_put = guard_put_locs.contains(&(ci, mi, b.id));
                            let is_null_clear = matches!(value, IrExpr::Null)
                                || matches!(value, IrExpr::CheckCast { expr, .. } if matches!(expr.as_ref(), IrExpr::Null));
                            if !is_guard_put && !is_null_clear {
                                disqualified.insert(fk);
                            }
                        }
                    }
                    if in_dead_read_block {
                        continue;
                    }
                    for e in crate::temps::stmt_exprs(st) {
                        crate::temps::visit_exprs_pub(e, &mut |x| {
                            if let IrExpr::GetStatic { field, .. }
                            | IrExpr::PostIncStatic { field, .. } = x
                            {
                                let fk = (
                                    hierarchy
                                        .declaring_field_owner(field)
                                        .unwrap_or(&field.owner)
                                        .to_string(),
                                    field.name.clone(),
                                    field.descriptor.clone(),
                                );
                                if guard_sites.contains_key(&fk) {
                                    disqualified.insert(fk);
                                }
                            }
                        });
                    }
                }
                let check_term_expr = |e: &IrExpr, disq: &mut HashSet<StaticFieldKey>| {
                    crate::temps::visit_exprs_pub(e, &mut |x| {
                        if let IrExpr::GetStatic { field, .. }
                        | IrExpr::PostIncStatic { field, .. } = x
                        {
                            let fk = (
                                hierarchy
                                    .declaring_field_owner(field)
                                    .unwrap_or(&field.owner)
                                    .to_string(),
                                field.name.clone(),
                                field.descriptor.clone(),
                            );
                            if guard_sites.contains_key(&fk) {
                                disq.insert(fk);
                            }
                        }
                    });
                };
                match &b.terminator {
                    IrTerminator::CondBranch { cond, .. } => {
                        if !guard_cond_locs.contains(&(ci, mi, bi)) {
                            fn visit_cond(c: &IrCondition, f: &mut impl FnMut(&IrExpr)) {
                                match c {
                                    IrCondition::IsNull { expr, .. } => f(expr),
                                    IrCondition::IntCmp { lhs, rhs, .. }
                                    | IrCondition::RefCmp { lhs, rhs, .. } => {
                                        f(lhs);
                                        f(rhs);
                                    }
                                    IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                                        visit_cond(a, f);
                                        visit_cond(b, f);
                                    }
                                }
                            }
                            visit_cond(cond, &mut |e| check_term_expr(e, &mut disqualified));
                        }
                    }
                    IrTerminator::Switch { expr: key, .. }
                    | IrTerminator::Return(Some(key))
                    | IrTerminator::Throw(key) => {
                        check_term_expr(key, &mut disqualified);
                    }
                    _ => {}
                }
            }
        }
    }

    let stripped: HashSet<StaticFieldKey> = guard_sites
        .keys()
        .filter(|fk| !disqualified.contains(*fk))
        .cloned()
        .collect();
    if stripped.is_empty() {
        return stripped;
    }

    let mut dirty_methods: HashSet<(usize, usize)> = HashSet::new();
    for fk in &stripped {
        for &(ci, mi, bi, _, _, merge) in &guard_sites[fk] {
            lifted_by_class[ci][mi].blocks[bi].terminator = IrTerminator::Goto(merge);
            dirty_methods.insert((ci, mi));
        }
    }
    // Also strip any `PutStatic(fk, Null)` shutdown clears for stripped fields.
    for (ci, irs) in lifted_by_class.iter_mut().enumerate() {
        for (mi, ir) in irs.iter_mut().enumerate() {
            let mut removed = false;
            for b in &mut ir.blocks {
                let before = b.stmts.len();
                b.stmts.retain(|st| {
                    if let IrStmt::PutStatic { field, .. } = st {
                        let fk = (
                            hierarchy
                                .declaring_field_owner(field)
                                .unwrap_or(&field.owner)
                                .to_string(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        );
                        !stripped.contains(&fk)
                    } else {
                        true
                    }
                });
                if b.stmts.len() != before {
                    removed = true;
                }
            }
            if removed {
                dirty_methods.insert((ci, mi));
            }
        }
    }
    for (ci, mi) in dirty_methods {
        simplify_cfg(&mut lifted_by_class[ci][mi]);
    }
    stripped
}

/// Collapses Java's `new StringBuffer(init?).append(a).append(b)...toString()` (and `StringBuilder`)
/// chains into `IrExpr::StringConcat(parts)` and removes the dead intermediate `StringBuffer` temps.
fn collapse_string_buffers(method: &mut IrMethod) -> bool {
    let mut changed = false;

    for b in &mut method.blocks {
        // Track temp -> (accumulated parts, chain temp IDs) for StringBuffer/StringBuilder instances
        let mut sb_chains: HashMap<u32, (Vec<IrExpr>, Vec<u32>)> = HashMap::new();
        let mut dead_sb_temps: HashSet<u32> = HashSet::new();

        for s in &mut b.stmts {
            rewrite_stmt_exprs(s, &mut |e| {
                if try_collapse_nested_sb(e) {
                    changed = true;
                }
            });

            if let IrStmt::AssignTemp { id, value, .. } = s {
                if let Some(parts) = match_sb_new(value) {
                    sb_chains.insert(*id, (parts, vec![*id]));
                    continue;
                }
                if let IrExpr::Invoke {
                    method: mref,
                    receiver: Some(recv),
                    args,
                    ..
                } = value
                    && is_string_buffer_class(&mref.owner)
                    && let IrExpr::Temp(recv_id, _) = recv.as_ref()
                    && let Some((prev_parts, prev_ids)) = sb_chains.get(recv_id).cloned()
                {
                    if mref.name == "append" && args.len() == 1 {
                        let mut next_parts = prev_parts;
                        next_parts.push(normalize_sb_append_arg(&mref.descriptor, args[0].clone()));
                        let mut next_ids = prev_ids;
                        next_ids.push(*id);
                        sb_chains.insert(*id, (next_parts, next_ids));
                        continue;
                    } else if mref.name == "toString" && args.is_empty() {
                        *value = IrExpr::StringConcat(prev_parts);
                        dead_sb_temps.extend(prev_ids);
                        changed = true;
                        continue;
                    }
                }
            }
        }

        // Unwrap any `String.valueOf(x)` that was newly inlined inside a `StringConcat`
        for s in &mut b.stmts {
            rewrite_stmt_exprs(s, &mut |e| {
                if let IrExpr::StringConcat(parts) = e {
                    for p in parts.iter_mut() {
                        let unwrapped = unwrap_string_valueof(p.clone());
                        if unwrapped != *p {
                            *p = unwrapped;
                            changed = true;
                        }
                    }
                }
            });
        }

        if !dead_sb_temps.is_empty() {
            // Count uses of each temp after collapsing `toString()` to ensure we only delete
            // intermediate StringBuffer temps that have zero remaining uses.
            let mut uses: HashMap<u32, usize> = HashMap::new();
            for s in &b.stmts {
                if let IrStmt::AssignTemp { id, .. } = s
                    && dead_sb_temps.contains(id)
                {
                    continue;
                }
                count_temp_uses_stmt(s, &mut uses);
            }
            count_temp_uses_term(&b.terminator, &mut uses);

            b.stmts.retain(|s| {
                if let IrStmt::AssignTemp { id, .. } = s
                    && dead_sb_temps.contains(id)
                    && uses.get(id).copied().unwrap_or(0) == 0
                {
                    return false;
                }
                true
            });
        }

        rewrite_term_exprs(&mut b.terminator, &mut |e| {
            if try_collapse_nested_sb(e) {
                changed = true;
            }
        });
    }

    changed
}

fn is_string_buffer_class(cls: &str) -> bool {
    matches!(cls, "java/lang/StringBuffer" | "java/lang/StringBuilder")
}

/// Folds internal `t = Alloc(C); ...; t.<init>(args)` (and discarded `Alloc(C).<init>(args)`)
/// pairs within a basic block into a single `t = NewObject { class: C, ctor_desc, args }`
/// placed at the `<init>` site so evaluation order is preserved and single-use temp inlining
/// can fold `new C(args)` directly into assignments and call arguments.
fn fold_internal_constructors(method: &mut IrMethod) -> bool {
    let mut changed = false;
    for b in &mut method.blocks {
        let mut i = 0;
        while i < b.stmts.len() {
            // Shape 1: `t = Alloc(cls); ...; Invoke(Special, cls.<init>, recv=Temp(t), args)`
            let temp_ctor = match &b.stmts[i] {
                IrStmt::Expr(IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method: mref,
                    receiver: Some(recv),
                    ..
                }) if mref.name == "<init>" => match recv.as_ref() {
                    IrExpr::Temp(tid, _) => {
                        Some((*tid, mref.owner.clone(), mref.descriptor.clone()))
                    }
                    _ => None,
                },
                _ => None,
            };

            if let Some((tid, owner, desc)) = temp_ctor {
                if let Some(pos) = b.stmts[..i].iter().rposition(|s| {
                    matches!(
                        s,
                        IrStmt::AssignTemp {
                            id,
                            value: IrExpr::Alloc(cls),
                            ..
                        } if *id == tid && cls == &owner
                    )
                }) {
                    let used_between = b.stmts[pos + 1..i].iter().any(|s| {
                        let mut reads = HashMap::new();
                        count_temp_uses_stmt(s, &mut reads);
                        reads.contains_key(&tid)
                    });
                    let used_in_args = match &b.stmts[i] {
                        IrStmt::Expr(IrExpr::Invoke { args, .. }) => args.iter().any(|a| {
                            let mut reads = HashMap::new();
                            count_temp_uses_expr(a, &mut reads);
                            reads.contains_key(&tid)
                        }),
                        _ => true,
                    };
                    if !used_between && !used_in_args {
                        let args =
                            match std::mem::replace(&mut b.stmts[i], IrStmt::Expr(IrExpr::Null)) {
                                IrStmt::Expr(IrExpr::Invoke { args, .. }) => args,
                                _ => unreachable!(),
                            };
                        b.stmts[i] = IrStmt::AssignTemp {
                            id: tid,
                            ty: IrType::Ref(owner.clone()),
                            value: IrExpr::NewObject {
                                class: owner,
                                ctor_desc: desc,
                                args,
                            },
                        };
                        b.stmts.remove(pos);
                        changed = true;
                        // `i` now points to the statement after the moved `AssignTemp`
                        continue;
                    }
                }
            }

            // Shape 2: `Invoke(Special, cls.<init>, recv=Alloc(cls), args)` (discarded result)
            let direct_ctor = matches!(
                &b.stmts[i],
                IrStmt::Expr(IrExpr::Invoke {
                    kind: InvokeKind::Special,
                    method: mref,
                    receiver: Some(recv),
                    ..
                }) if mref.name == "<init>"
                    && matches!(recv.as_ref(), IrExpr::Alloc(cls) if cls == &mref.owner)
            );
            if direct_ctor {
                let (owner, desc, args) =
                    match std::mem::replace(&mut b.stmts[i], IrStmt::Expr(IrExpr::Null)) {
                        IrStmt::Expr(IrExpr::Invoke { method, args, .. }) => {
                            (method.owner, method.descriptor, args)
                        }
                        _ => unreachable!(),
                    };
                b.stmts[i] = IrStmt::Expr(IrExpr::NewObject {
                    class: owner,
                    ctor_desc: desc,
                    args,
                });
                changed = true;
            }

            i += 1;
        }
    }
    changed
}

fn match_sb_new(e: &IrExpr) -> Option<Vec<IrExpr>> {
    if let IrExpr::NewExternal { class, args, .. } = e
        && is_string_buffer_class(class)
    {
        if args.is_empty() {
            return Some(Vec::new());
        }
        if args.len() == 1 {
            // Skip `new StringBuffer(int capacity)` -- only keep initial String argument!
            if matches!(args[0].ty(), crate::types::IrType::Ref(ref c) if c == "java/lang/String") {
                return Some(vec![unwrap_string_valueof(args[0].clone())]);
            }
            return Some(Vec::new());
        }
    }
    None
}

fn try_collapse_nested_sb(e: &mut IrExpr) -> bool {
    if let IrExpr::Invoke {
        method: mref,
        receiver: Some(recv),
        args,
        ..
    } = e
        && is_string_buffer_class(&mref.owner)
        && mref.name == "toString"
        && args.is_empty()
    {
        if let Some(parts) = extract_sb_chain(recv) {
            *e = IrExpr::StringConcat(parts);
            return true;
        }
    }
    false
}

fn extract_sb_chain(e: &IrExpr) -> Option<Vec<IrExpr>> {
    if let Some(parts) = match_sb_new(e) {
        return Some(parts);
    }
    if let IrExpr::Invoke {
        method: mref,
        receiver: Some(recv),
        args,
        ..
    } = e
        && is_string_buffer_class(&mref.owner)
        && mref.name == "append"
        && args.len() == 1
    {
        let mut parts = extract_sb_chain(recv)?;
        parts.push(normalize_sb_append_arg(&mref.descriptor, args[0].clone()));
        return Some(parts);
    }
    None
}

/// Preserves char (`(C)`), boolean (`(Z)`), and char[] (`([C)`) formatting when collapsing
/// `StringBuffer.append(...)` into `IrExpr::StringConcat`, since JVM widens `char`/`boolean`
/// to numeric `IrType::Int` in TypeScript.
fn normalize_sb_append_arg(append_desc: &str, arg: IrExpr) -> IrExpr {
    let wrap_desc = if append_desc.starts_with("(C)") {
        Some("(C)Ljava/lang/String;")
    } else if append_desc.starts_with("(Z)") {
        Some("(Z)Ljava/lang/String;")
    } else if append_desc.starts_with("([C)") {
        Some("([C)Ljava/lang/String;")
    } else {
        None
    };
    if let Some(desc) = wrap_desc {
        return IrExpr::Invoke {
            kind: InvokeKind::Static,
            method: lazarus_classfile::MemberRef {
                owner: "java/lang/String".to_string(),
                name: "valueOf".to_string(),
                descriptor: desc.to_string(),
                is_interface: false,
            },
            receiver: None,
            args: vec![arg],
            ret_ty: crate::types::IrType::Ref("java/lang/String".to_string()),
        };
    }
    unwrap_string_valueof(arg)
}

/// Unwraps redundant `String.valueOf(x)` inside a `StringConcat` chain so
/// `new StringBuffer(String.valueOf(a)).append(b).toString()` becomes `a + b`.
fn unwrap_string_valueof(e: IrExpr) -> IrExpr {
    if let IrExpr::Invoke {
        kind: InvokeKind::Static,
        method,
        args,
        ..
    } = &e
        && method.owner == "java/lang/String"
        && method.name == "valueOf"
        && args.len() == 1
        && method.descriptor != "([C)Ljava/lang/String;"
        && method.descriptor != "(C)Ljava/lang/String;"
        && method.descriptor != "(Z)Ljava/lang/String;"
    {
        return args[0].clone();
    }
    e
}

/// Inlines single-use `$tN` temporaries within each basic block (strictly preserving JVM
/// evaluation order and side effects) and removes dead pure temporary assignments.
fn inline_single_use_temps(method: &mut IrMethod) -> bool {
    let mut changed = false;

    for b in &mut method.blocks {
        // Count uses of each temp id in this block
        let mut use_counts: HashMap<u32, usize> = HashMap::new();
        for s in &b.stmts {
            count_temp_uses_stmt(s, &mut use_counts);
        }
        count_temp_uses_term(&b.terminator, &mut use_counts);

        // 1. Delete unused pure temps; downgrade unused side-effecting temps to `IrStmt::Expr`
        let mut new_stmts = Vec::with_capacity(b.stmts.len());
        for s in b.stmts.drain(..) {
            if let IrStmt::AssignTemp { id, value, .. } = &s
                && use_counts.get(id).copied().unwrap_or(0) == 0
            {
                changed = true;
                if expr_has_side_effect(value) {
                    new_stmts.push(IrStmt::Expr(value.clone()));
                }
                continue;
            }
            new_stmts.push(s);
        }
        b.stmts = new_stmts;

        // 2. Inline single-use temps into their immediately-following consumer (or across pure/non-conflicting stmts)
        let mut i = 0;
        while i < b.stmts.len() {
            let candidate = if let IrStmt::AssignTemp { id, value, .. } = &b.stmts[i] {
                if use_counts.get(id).copied().unwrap_or(0) == 1 {
                    Some((*id, value.clone()))
                } else {
                    None
                }
            } else {
                None
            };

            let Some((tid, val)) = candidate else {
                i += 1;
                continue;
            };

            // Never inline `Alloc` (paired with `$init_N` right after, keeping `const x = new Foo(); x.$init();`)
            if matches!(val, IrExpr::Alloc(_)) {
                i += 1;
                continue;
            }

            // Find the single consumer statement (or terminator) after index `i`
            let mut consumer_idx: Option<usize> = None;
            let mut safe = true;
            for j in (i + 1)..b.stmts.len() {
                let mut c = HashMap::new();
                count_temp_uses_stmt(&b.stmts[j], &mut c);
                if c.get(&tid).copied().unwrap_or(0) > 0 {
                    // Safe to inline into `b.stmts[j]` if it's the first-evaluated part OR `val`
                    // does not conflict with the consumer statement's RHS evaluation (note: the LHS
                    // write of `dst = rhs` happens AFTER `rhs` is evaluated, so `$t = $s0; ...; $s0 = $t;`
                    // safely collapses to `$s0 = $s0` and is eliminated!).
                    let consumer_ok = if j == i + 1 {
                        true
                    } else if !expr_has_side_effect(&val) && !expr_reads_heap(&val) {
                        !stmt_postinc_mutates_local_in(&b.stmts[j], &val)
                    } else {
                        !expr_conflicts_with_stmt(&val, &b.stmts[j])
                    };
                    if consumer_ok {
                        consumer_idx = Some(j);
                    } else {
                        safe = false;
                    }
                    break;
                }
                if stmt_blocks_motion(&val, &b.stmts[j]) {
                    safe = false;
                    break;
                }
            }

            if !safe {
                i += 1;
                continue;
            }

            if let Some(j) = consumer_idx {
                // Only inline side-effecting `val` into `b.stmts[j]` when `Temp(tid)` appears as
                // the very first evaluated expression (or `b.stmts[j]` has no earlier side-effects
                // before `Temp(tid)`).
                if expr_has_side_effect(&val)
                    && !can_inline_effectful_into_stmt(&b.stmts[j], EffectTarget::Temp(tid))
                {
                    i += 1;
                    continue;
                }
                substitute_temp_stmt(&mut b.stmts[j], tid, &val);
                b.stmts.remove(i);
                changed = true;
                continue;
            }

            // Check terminator
            let mut tc = HashMap::new();
            count_temp_uses_term(&b.terminator, &mut tc);
            if tc.get(&tid).copied().unwrap_or(0) == 1 {
                if expr_has_side_effect(&val)
                    && !can_inline_effectful_into_term(&b.terminator, EffectTarget::Temp(tid))
                {
                    i += 1;
                    continue;
                }
                substitute_temp_term(&mut b.terminator, tid, &val);
                b.stmts.remove(i);
                changed = true;
                continue;
            }

            i += 1;
        }
    }

    changed
}

fn expr_has_side_effect(e: &IrExpr) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_)
        | IrExpr::Local(_, _)
        | IrExpr::Temp(_, _)
        | IrExpr::StackReg(_, _) => false,
        IrExpr::GetField { receiver, .. } => !matches!(receiver.as_ref(), IrExpr::This(_)),
        IrExpr::NewExternal { class, args, .. }
            if class == "java/lang/Object" && args.is_empty() =>
        {
            false
        }
        IrExpr::Invoke { .. }
        | IrExpr::NewExternal { .. }
        | IrExpr::NewObject { .. }
        | IrExpr::Alloc(_)
        | IrExpr::NewArray { .. }
        | IrExpr::MultiANewArray { .. }
        | IrExpr::ArrayInit { .. }
        | IrExpr::CheckCast { .. }
        | IrExpr::ArrayLoad { .. }
        | IrExpr::ArrayLength(_)
        | IrExpr::GetStatic { .. }
        | IrExpr::PostIncField { .. }
        | IrExpr::PostIncStatic { .. }
        | IrExpr::PostIncLocal { .. } => true,
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            matches!(
                op,
                crate::types::BinOp::IDiv
                    | crate::types::BinOp::IRem
                    | crate::types::BinOp::LDiv
                    | crate::types::BinOp::LRem
            ) || expr_has_side_effect(lhs)
                || expr_has_side_effect(rhs)
        }
        IrExpr::UnOp { operand, .. } | IrExpr::InstanceOf { expr: operand, .. } => {
            expr_has_side_effect(operand)
        }
        IrExpr::StringConcat(parts) => parts.iter().any(expr_has_side_effect),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_has_side_effect(cond)
                || expr_has_side_effect(then_expr)
                || expr_has_side_effect(else_expr)
        }
    }
}

fn cond_has_side_effect(cond: &IrCondition) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_has_side_effect(lhs) || expr_has_side_effect(rhs)
        }
        IrCondition::IsNull { expr, .. } => expr_has_side_effect(expr),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_has_side_effect(a) || cond_has_side_effect(b)
        }
    }
}

fn expr_reads_heap(e: &IrExpr) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_)
        | IrExpr::Local(_, _)
        | IrExpr::Temp(_, _)
        | IrExpr::StackReg(_, _) => false,
        IrExpr::BinOp { lhs, rhs, .. } => expr_reads_heap(lhs) || expr_reads_heap(rhs),
        IrExpr::UnOp { operand, .. } | IrExpr::InstanceOf { expr: operand, .. } => {
            expr_reads_heap(operand)
        }
        IrExpr::StringConcat(parts) => parts.iter().any(expr_reads_heap),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => cond_reads_heap(cond) || expr_reads_heap(then_expr) || expr_reads_heap(else_expr),
        _ => true,
    }
}

fn cond_reads_heap(cond: &IrCondition) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_reads_heap(lhs) || expr_reads_heap(rhs)
        }
        IrCondition::IsNull { expr, .. } => expr_reads_heap(expr),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => cond_reads_heap(a) || cond_reads_heap(b),
    }
}

fn stmt_postinc_mutates_local_in(intervening: &IrStmt, val: &IrExpr) -> bool {
    let mut written = HashSet::new();
    collect_postinc_locals_stmt(intervening, &mut written);
    written.into_iter().any(|lv| expr_mentions_local(val, lv))
}

fn stmt_blocks_motion(val: &IrExpr, intervening: &IrStmt) -> bool {
    if expr_has_side_effect(val) {
        // Don't reorder any side-effecting expression across another statement
        return true;
    }
    if val.is_pure_atom() {
        return false;
    }
    if !expr_reads_heap(val) {
        // `val` only reads locals / stack regs / constants -- heap writes and method calls CANNOT
        // mutate local variables or stack registers in Java/JS!
        if stmt_postinc_mutates_local_in(intervening, val) {
            return true;
        }
        return match intervening {
            IrStmt::AssignLocal { dst, .. } => expr_mentions_local(val, *dst),
            IrStmt::AssignStackReg { reg, .. } => expr_mentions_stack(val, *reg),
            _ => false,
        };
    }
    // Special case: `this.fieldA` cannot be aliased by writing a distinct `this.fieldB` or array element
    if let IrExpr::GetField {
        receiver: r1,
        field: f1,
        ..
    } = val
        && matches!(r1.as_ref(), IrExpr::This(_))
    {
        return match intervening {
            IrStmt::AssignLocal { value, .. }
            | IrStmt::AssignTemp { value, .. }
            | IrStmt::AssignStackReg { value, .. } => expr_has_side_effect(value),
            IrStmt::PutField {
                receiver: r2,
                field: f2,
                value,
            } => !(matches!(r2, IrExpr::This(_)) && f1 != f2 && !expr_has_side_effect(value)),
            IrStmt::ArrayStore {
                array,
                index,
                value,
                ..
            } => {
                expr_has_side_effect(array)
                    || expr_has_side_effect(index)
                    || expr_has_side_effect(value)
            }
            _ => true,
        };
    }
    // General heap-reading expression: don't move past any heap write or effectful statement
    match intervening {
        IrStmt::AssignLocal { dst, value } => {
            expr_mentions_local(val, *dst) || expr_has_side_effect(value)
        }
        IrStmt::AssignStackReg { reg, value, .. } => {
            expr_mentions_stack(val, *reg) || expr_has_side_effect(value)
        }
        IrStmt::ArrayStore { .. }
        | IrStmt::PutField { .. }
        | IrStmt::PutStatic { .. }
        | IrStmt::Expr(_) => true,
        IrStmt::AssignTemp { value, .. } => expr_has_side_effect(value),
        IrStmt::MonitorEnter(_) | IrStmt::MonitorExit(_) => true,
    }
}

/// Folds JVM post-increment/post-decrement temp sequences into native `x++` / `x--`:
/// - `$t0 = this.f; this.f = ($t0 + 1) | 0; <use $t0>` -> `<use this.f++>`
/// - `$t0 = Foo.f; Foo.f = ($t0 + 1) | 0; <use $t0>` -> `<use Foo.f++>`
/// - `$t0 = var1; var1 = ($t0 + 1) | 0; <use $t0>` -> `<use var1++>`
fn fold_post_increments(method: &mut IrMethod) -> bool {
    let mut changed = false;

    for b in &mut method.blocks {
        let mut use_counts: HashMap<u32, usize> = HashMap::new();
        for s in &b.stmts {
            count_temp_uses_stmt(s, &mut use_counts);
        }
        count_temp_uses_term(&b.terminator, &mut use_counts);

        let mut i = 0;
        while i + 1 < b.stmts.len() {
            // Identify a candidate temp load `$t = recv.f | C.f | lv` at `b.stmts[i]`.
            let (cand_tid, cand_field, cand_local) = match &b.stmts[i] {
                IrStmt::AssignTemp {
                    id,
                    value:
                        IrExpr::GetField {
                            field,
                            ty: crate::types::IrType::Int,
                            ..
                        },
                    ..
                } if field.descriptor == "I" => (*id, Some(field.clone()), None),
                IrStmt::AssignTemp {
                    id,
                    value:
                        IrExpr::GetStatic {
                            field,
                            ty: crate::types::IrType::Int,
                        },
                    ..
                } if field.descriptor == "I" => (*id, Some(field.clone()), None),
                IrStmt::AssignTemp {
                    id,
                    value: IrExpr::Local(lv, crate::types::IrType::Int),
                    ..
                } => (*id, None, Some(*lv)),
                _ => {
                    i += 1;
                    continue;
                }
            };

            // Scan forward across intervening non-conflicting pure temp loads (e.g. `$t4 = arr;`
            // evaluated between `$t3 = count;` and `count = $t3 + 1;` in `arr[count++] = v;`).
            let mut inc_idx: Option<usize> = None;
            let mut matched = None;
            let mut k = i + 1;
            while k < b.stmts.len() {
                let m = match (&b.stmts[i], &b.stmts[k]) {
                    // 1. Instance int field: `$t = recv.f; [pure loads...]; recv.f = $t +/- 1;`
                    (
                        IrStmt::AssignTemp {
                            id: tid,
                            value:
                                IrExpr::GetField {
                                    receiver,
                                    field,
                                    ty: crate::types::IrType::Int,
                                },
                            ..
                        },
                        IrStmt::PutField {
                            receiver: r2,
                            field: f2,
                            value: inc_val,
                        },
                    ) if field.descriptor == "I"
                        && field == f2
                        && receiver.as_ref() == r2
                        && receiver.is_pure_atom()
                        && use_counts.get(tid).copied().unwrap_or(0) == 2 =>
                    {
                        match_temp_inc_delta(inc_val, *tid).map(|delta| {
                            (
                                *tid,
                                IrExpr::PostIncField {
                                    receiver: receiver.clone(),
                                    field: field.clone(),
                                    delta,
                                },
                                Some(field.clone()),
                                None::<LocalVar>,
                            )
                        })
                    }
                    // 2. Static int field: `$t = C.f; [pure loads...]; C.f = $t +/- 1;`
                    (
                        IrStmt::AssignTemp {
                            id: tid,
                            value:
                                IrExpr::GetStatic {
                                    field,
                                    ty: crate::types::IrType::Int,
                                },
                            ..
                        },
                        IrStmt::PutStatic {
                            field: f2,
                            value: inc_val,
                        },
                    ) if field.descriptor == "I"
                        && field == f2
                        && use_counts.get(tid).copied().unwrap_or(0) == 2 =>
                    {
                        match_temp_inc_delta(inc_val, *tid).map(|delta| {
                            (
                                *tid,
                                IrExpr::PostIncStatic {
                                    field: field.clone(),
                                    delta,
                                },
                                Some(field.clone()),
                                None::<LocalVar>,
                            )
                        })
                    }
                    // 3. Local int var: `$t = lv; [pure loads...]; lv = $t +/- 1;`
                    (
                        IrStmt::AssignTemp {
                            id: tid,
                            value: IrExpr::Local(lv, crate::types::IrType::Int),
                            ..
                        },
                        IrStmt::AssignLocal {
                            dst: lv2,
                            value: inc_val,
                        },
                    ) if lv == lv2 => {
                        let expected_uses = if match_temp_inc_delta(inc_val, *tid).is_some() {
                            2
                        } else if match_local_inc_delta(inc_val, *lv).is_some() {
                            1
                        } else {
                            0
                        };
                        if expected_uses > 0
                            && use_counts.get(tid).copied().unwrap_or(0) == expected_uses
                        {
                            match_temp_inc_delta(inc_val, *tid)
                                .or_else(|| match_local_inc_delta(inc_val, *lv))
                                .map(|delta| {
                                    (
                                        *tid,
                                        IrExpr::PostIncLocal { var: *lv, delta },
                                        None,
                                        Some(*lv),
                                    )
                                })
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if m.is_some() {
                    inc_idx = Some(k);
                    matched = m;
                    break;
                }
                // Only skip past a pure non-aliasing `AssignTemp` that doesn't touch `cand_tid`
                // or the incremented field/local.
                let can_skip = match &b.stmts[k] {
                    IrStmt::AssignTemp {
                        id: mid_id,
                        value: mid_val,
                        ..
                    } if *mid_id != cand_tid => {
                        let mut mid_uses = HashMap::new();
                        count_temp_uses_expr(mid_val, &mut mid_uses);
                        let touches_tid = mid_uses.get(&cand_tid).copied().unwrap_or(0) > 0;
                        let touches_local =
                            cand_local.is_some_and(|lv| expr_mentions_local(mid_val, lv));
                        let ok_val = match mid_val {
                            IrExpr::GetStatic { field: mf, .. } => cand_field.as_ref() != Some(mf),
                            IrExpr::GetField {
                                receiver: mr,
                                field: mf,
                                ..
                            } => mr.is_pure_atom() && cand_field.as_ref() != Some(mf),
                            _ => !expr_has_side_effect(mid_val),
                        };
                        !touches_tid && !touches_local && ok_val
                    }
                    _ => false,
                };
                if !can_skip {
                    break;
                }
                k += 1;
            }

            let (Some(inc_pos), Some((tid, repl, field_guard, local_guard))) = (inc_idx, matched)
            else {
                i += 1;
                continue;
            };

            // Consumer must be immediately following statement `inc_pos + 1` or block terminator,
            // and must not otherwise read/write the incremented field/local or invoke methods.
            if inc_pos + 1 < b.stmts.len() {
                let mut c = HashMap::new();
                count_temp_uses_stmt(&b.stmts[inc_pos + 1], &mut c);
                if c.get(&tid).copied().unwrap_or(0) == 1
                    && consumer_stmt_safe_for_postinc(
                        &b.stmts[inc_pos + 1],
                        field_guard.as_ref(),
                        local_guard,
                    )
                {
                    substitute_temp_stmt(&mut b.stmts[inc_pos + 1], tid, &repl);
                    b.stmts.remove(inc_pos);
                    b.stmts.remove(i);
                    changed = true;
                    continue;
                }
            } else {
                let mut c = HashMap::new();
                count_temp_uses_term(&b.terminator, &mut c);
                if c.get(&tid).copied().unwrap_or(0) == 1
                    && consumer_term_safe_for_postinc(
                        &b.terminator,
                        field_guard.as_ref(),
                        local_guard,
                    )
                {
                    substitute_temp_term(&mut b.terminator, tid, &repl);
                    b.stmts.remove(inc_pos);
                    b.stmts.remove(i);
                    changed = true;
                    continue;
                }
            }

            i += 1;
        }
    }

    changed
}

fn match_temp_inc_delta(e: &IrExpr, tid: u32) -> Option<i32> {
    if let IrExpr::BinOp { op, lhs, rhs, .. } = e {
        match op {
            crate::types::BinOp::IAdd => match (lhs.as_ref(), rhs.as_ref()) {
                (IrExpr::Temp(id, _), IrExpr::IntConst(1))
                | (IrExpr::IntConst(1), IrExpr::Temp(id, _))
                    if *id == tid =>
                {
                    Some(1)
                }
                (IrExpr::Temp(id, _), IrExpr::IntConst(-1))
                | (IrExpr::IntConst(-1), IrExpr::Temp(id, _))
                    if *id == tid =>
                {
                    Some(-1)
                }
                _ => None,
            },
            crate::types::BinOp::ISub => match (lhs.as_ref(), rhs.as_ref()) {
                (IrExpr::Temp(id, _), IrExpr::IntConst(1)) if *id == tid => Some(-1),
                (IrExpr::Temp(id, _), IrExpr::IntConst(-1)) if *id == tid => Some(1),
                _ => None,
            },
            _ => None,
        }
    } else {
        None
    }
}

fn match_local_inc_delta(e: &IrExpr, lv: LocalVar) -> Option<i32> {
    if let IrExpr::BinOp { op, lhs, rhs, .. } = e {
        match op {
            crate::types::BinOp::IAdd => match (lhs.as_ref(), rhs.as_ref()) {
                (IrExpr::Local(l, _), IrExpr::IntConst(1))
                | (IrExpr::IntConst(1), IrExpr::Local(l, _))
                    if *l == lv =>
                {
                    Some(1)
                }
                (IrExpr::Local(l, _), IrExpr::IntConst(-1))
                | (IrExpr::IntConst(-1), IrExpr::Local(l, _))
                    if *l == lv =>
                {
                    Some(-1)
                }
                _ => None,
            },
            crate::types::BinOp::ISub => match (lhs.as_ref(), rhs.as_ref()) {
                (IrExpr::Local(l, _), IrExpr::IntConst(1)) if *l == lv => Some(-1),
                (IrExpr::Local(l, _), IrExpr::IntConst(-1)) if *l == lv => Some(1),
                _ => None,
            },
            _ => None,
        }
    } else {
        None
    }
}

fn expr_conflicts_postinc(
    e: &IrExpr,
    field: Option<&lazarus_classfile::MemberRef>,
    lv: Option<LocalVar>,
) -> bool {
    match e {
        IrExpr::Invoke { .. } | IrExpr::NewExternal { .. } | IrExpr::NewObject { .. } => {
            field.is_some()
        }
        IrExpr::GetField {
            field: f, receiver, ..
        }
        | IrExpr::PostIncField {
            field: f, receiver, ..
        } => field.is_some_and(|fg| fg == f) || expr_conflicts_postinc(receiver, field, lv),
        IrExpr::GetStatic { field: f, .. } | IrExpr::PostIncStatic { field: f, .. } => {
            field.is_some_and(|fg| fg == f)
        }
        IrExpr::Local(l, _) | IrExpr::PostIncLocal { var: l, .. } => lv.is_some_and(|lg| lg == *l),
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => expr_conflicts_postinc(lhs, field, lv) || expr_conflicts_postinc(rhs, field, lv),
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_conflicts_postinc(operand, field, lv),
        IrExpr::MultiANewArray { dims, .. }
        | IrExpr::ArrayInit { elements: dims, .. }
        | IrExpr::StringConcat(dims) => dims.iter().any(|d| expr_conflicts_postinc(d, field, lv)),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_conflicts_postinc(cond, field, lv)
                || expr_conflicts_postinc(then_expr, field, lv)
                || expr_conflicts_postinc(else_expr, field, lv)
        }
        _ => false,
    }
}

fn consumer_stmt_safe_for_postinc(
    s: &IrStmt,
    field: Option<&lazarus_classfile::MemberRef>,
    lv: Option<LocalVar>,
) -> bool {
    match s {
        IrStmt::AssignLocal { dst, value } => {
            !lv.is_some_and(|lg| lg == *dst) && !expr_conflicts_postinc(value, field, lv)
        }
        IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::Expr(value) => !expr_conflicts_postinc(value, field, lv),
        IrStmt::PutStatic { field: f, value } => {
            !field.is_some_and(|fg| fg == f) && !expr_conflicts_postinc(value, field, lv)
        }
        IrStmt::PutField {
            receiver,
            field: f,
            value,
        } => {
            !field.is_some_and(|fg| fg == f)
                && !expr_conflicts_postinc(receiver, field, lv)
                && !expr_conflicts_postinc(value, field, lv)
        }
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            !expr_conflicts_postinc(array, field, lv)
                && !expr_conflicts_postinc(index, field, lv)
                && !expr_conflicts_postinc(value, field, lv)
        }
        _ => false,
    }
}

fn consumer_term_safe_for_postinc(
    t: &IrTerminator,
    field: Option<&lazarus_classfile::MemberRef>,
    lv: Option<LocalVar>,
) -> bool {
    match t {
        IrTerminator::Return(Some(e))
        | IrTerminator::Throw(e)
        | IrTerminator::Switch { expr: e, .. } => !expr_conflicts_postinc(e, field, lv),
        IrTerminator::CondBranch { cond, .. } => !cond_conflicts_postinc(cond, field, lv),
        _ => false,
    }
}

fn cond_conflicts_postinc(
    c: &IrCondition,
    field: Option<&lazarus_classfile::MemberRef>,
    lv: Option<LocalVar>,
) -> bool {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_conflicts_postinc(lhs, field, lv) || expr_conflicts_postinc(rhs, field, lv)
        }
        IrCondition::IsNull { expr, .. } => expr_conflicts_postinc(expr, field, lv),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_conflicts_postinc(a, field, lv) || cond_conflicts_postinc(b, field, lv)
        }
    }
}

fn expr_conflicts_with_stmt(val: &IrExpr, stmt: &IrStmt) -> bool {
    stmt_blocks_motion(val, stmt)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EffectTarget {
    Temp(u32),
    Stack(StackReg),
}

/// Returns true if substituting a side-effecting expression for `target` in `stmt` preserves exact
/// left-to-right evaluation order (no other side-effecting subexpression is evaluated before `target`).
fn can_inline_effectful_into_stmt(stmt: &IrStmt, target: EffectTarget) -> bool {
    match stmt {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value) => is_first_effect_position(value, target) == EffectPos::FoundClean,
        IrStmt::PutField {
            receiver, value, ..
        } => match is_first_effect_position(receiver, target) {
            EffectPos::FoundClean => true,
            EffectPos::NotFoundClean => {
                is_first_effect_position(value, target) == EffectPos::FoundClean
            }
            _ => false,
        },
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => match is_first_effect_position(array, target) {
            EffectPos::FoundClean => true,
            EffectPos::NotFoundClean => match is_first_effect_position(index, target) {
                EffectPos::FoundClean => true,
                EffectPos::NotFoundClean => {
                    is_first_effect_position(value, target) == EffectPos::FoundClean
                }
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

fn can_inline_effectful_into_cond(cond: &IrCondition, target: EffectTarget) -> bool {
    match cond {
        IrCondition::IsNull { expr, .. } => {
            is_first_effect_position(expr, target) == EffectPos::FoundClean
        }
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            match is_first_effect_position(lhs, target) {
                EffectPos::FoundClean => true,
                EffectPos::NotFoundClean => {
                    is_first_effect_position(rhs, target) == EffectPos::FoundClean
                }
                _ => false,
            }
        }
        IrCondition::And(a, _) | IrCondition::Or(a, _) => can_inline_effectful_into_cond(a, target),
    }
}

fn can_inline_effectful_into_term(term: &IrTerminator, target: EffectTarget) -> bool {
    match term {
        IrTerminator::Return(Some(e))
        | IrTerminator::Throw(e)
        | IrTerminator::Switch { expr: e, .. } => {
            is_first_effect_position(e, target) == EffectPos::FoundClean
        }
        IrTerminator::CondBranch { cond, .. } => can_inline_effectful_into_cond(cond, target),
        _ => false,
    }
}

#[derive(PartialEq, Eq)]
enum EffectPos {
    FoundClean,
    NotFoundClean,
    Blocked,
}

fn is_first_effect_position(e: &IrExpr, target: EffectTarget) -> EffectPos {
    match e {
        IrExpr::Temp(id, _) if target == EffectTarget::Temp(*id) => EffectPos::FoundClean,
        IrExpr::StackReg(r, _) if target == EffectTarget::Stack(*r) => EffectPos::FoundClean,
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_)
        | IrExpr::Local(_, _)
        | IrExpr::Temp(_, _)
        | IrExpr::StackReg(_, _) => EffectPos::NotFoundClean,
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            match is_first_effect_position(operand, target) {
                EffectPos::FoundClean => EffectPos::FoundClean,
                EffectPos::NotFoundClean => {
                    if expr_has_side_effect(e) {
                        EffectPos::Blocked
                    } else {
                        EffectPos::NotFoundClean
                    }
                }
                EffectPos::Blocked => EffectPos::Blocked,
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => match is_first_effect_position(lhs, target) {
            EffectPos::FoundClean => EffectPos::FoundClean,
            EffectPos::NotFoundClean => is_first_effect_position(rhs, target),
            EffectPos::Blocked => EffectPos::Blocked,
        },
        IrExpr::ArrayLoad { array, index, .. } => match is_first_effect_position(array, target) {
            EffectPos::FoundClean => EffectPos::FoundClean,
            EffectPos::NotFoundClean => match is_first_effect_position(index, target) {
                EffectPos::FoundClean => EffectPos::FoundClean,
                _ => EffectPos::Blocked,
            },
            EffectPos::Blocked => EffectPos::Blocked,
        },
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                match is_first_effect_position(r, target) {
                    EffectPos::FoundClean => return EffectPos::FoundClean,
                    EffectPos::Blocked => return EffectPos::Blocked,
                    EffectPos::NotFoundClean => {}
                }
            }
            for a in args {
                match is_first_effect_position(a, target) {
                    EffectPos::FoundClean => return EffectPos::FoundClean,
                    EffectPos::Blocked => return EffectPos::Blocked,
                    EffectPos::NotFoundClean => {}
                }
            }
            EffectPos::Blocked
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                match is_first_effect_position(a, target) {
                    EffectPos::FoundClean => return EffectPos::FoundClean,
                    EffectPos::Blocked => return EffectPos::Blocked,
                    EffectPos::NotFoundClean => {}
                }
            }
            if expr_has_side_effect(e) {
                EffectPos::Blocked
            } else {
                EffectPos::NotFoundClean
            }
        }
        IrExpr::Ternary { cond, .. } => {
            if can_inline_effectful_into_cond(cond, target) {
                EffectPos::FoundClean
            } else {
                EffectPos::Blocked
            }
        }
        _ => EffectPos::Blocked,
    }
}

/// Returns true if `e` may mutate memory, invoke a method, allocate, cast, or divide/mod.
/// Read-only field/static/array loads return `false`, so they can safely inline past other
/// non-mutating subexpressions in an immediately-following statement outside `try` regions.
fn expr_has_mutating_effect(e: &IrExpr) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_)
        | IrExpr::Local(_, _)
        | IrExpr::Temp(_, _)
        | IrExpr::StackReg(_, _)
        | IrExpr::GetStatic { .. } => false,
        IrExpr::GetField { receiver, .. }
        | IrExpr::ArrayLength(receiver)
        | IrExpr::UnOp {
            operand: receiver, ..
        }
        | IrExpr::InstanceOf { expr: receiver, .. } => expr_has_mutating_effect(receiver),
        IrExpr::ArrayLoad { array, index, .. } => {
            expr_has_mutating_effect(array) || expr_has_mutating_effect(index)
        }
        IrExpr::BinOp { op, lhs, rhs, .. } => {
            matches!(
                op,
                crate::types::BinOp::IDiv
                    | crate::types::BinOp::IRem
                    | crate::types::BinOp::LDiv
                    | crate::types::BinOp::LRem
            ) || expr_has_mutating_effect(lhs)
                || expr_has_mutating_effect(rhs)
        }
        IrExpr::StringConcat(parts) => parts.iter().any(expr_has_mutating_effect),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_has_mutating_effect(cond)
                || expr_has_mutating_effect(then_expr)
                || expr_has_mutating_effect(else_expr)
        }
        IrExpr::Invoke { .. }
        | IrExpr::NewExternal { .. }
        | IrExpr::NewObject { .. }
        | IrExpr::Alloc(_)
        | IrExpr::NewArray { .. }
        | IrExpr::MultiANewArray { .. }
        | IrExpr::ArrayInit { .. }
        | IrExpr::CheckCast { .. }
        | IrExpr::PostIncField { .. }
        | IrExpr::PostIncStatic { .. }
        | IrExpr::PostIncLocal { .. } => true,
    }
}

fn cond_has_mutating_effect(cond: &IrCondition) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_has_mutating_effect(lhs) || expr_has_mutating_effect(rhs)
        }
        IrCondition::IsNull { expr, .. } => expr_has_mutating_effect(expr),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_has_mutating_effect(a) || cond_has_mutating_effect(b)
        }
    }
}

fn can_inline_readonly_into_stmt(stmt: &IrStmt, target: EffectTarget) -> bool {
    match stmt {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value) => {
            is_before_mutation_position(value, target) == EffectPos::FoundClean
        }
        IrStmt::PutField {
            receiver, value, ..
        } => match is_before_mutation_position(receiver, target) {
            EffectPos::FoundClean => true,
            EffectPos::NotFoundClean => {
                is_before_mutation_position(value, target) == EffectPos::FoundClean
            }
            _ => false,
        },
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => match is_before_mutation_position(array, target) {
            EffectPos::FoundClean => true,
            EffectPos::NotFoundClean => match is_before_mutation_position(index, target) {
                EffectPos::FoundClean => true,
                EffectPos::NotFoundClean => {
                    is_before_mutation_position(value, target) == EffectPos::FoundClean
                }
                _ => false,
            },
            _ => false,
        },
        _ => false,
    }
}

fn can_inline_readonly_into_cond(cond: &IrCondition, target: EffectTarget) -> bool {
    match cond {
        IrCondition::IsNull { expr, .. } => {
            is_before_mutation_position(expr, target) == EffectPos::FoundClean
        }
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            match is_before_mutation_position(lhs, target) {
                EffectPos::FoundClean => true,
                EffectPos::NotFoundClean => {
                    is_before_mutation_position(rhs, target) == EffectPos::FoundClean
                }
                _ => false,
            }
        }
        IrCondition::And(a, _) | IrCondition::Or(a, _) => can_inline_readonly_into_cond(a, target),
    }
}

fn can_inline_readonly_into_term(term: &IrTerminator, target: EffectTarget) -> bool {
    match term {
        IrTerminator::Return(Some(e))
        | IrTerminator::Throw(e)
        | IrTerminator::Switch { expr: e, .. } => {
            is_before_mutation_position(e, target) == EffectPos::FoundClean
        }
        IrTerminator::CondBranch { cond, .. } => can_inline_readonly_into_cond(cond, target),
        _ => false,
    }
}

fn is_before_mutation_position(e: &IrExpr, target: EffectTarget) -> EffectPos {
    match e {
        IrExpr::Temp(id, _) if target == EffectTarget::Temp(*id) => EffectPos::FoundClean,
        IrExpr::StackReg(r, _) if target == EffectTarget::Stack(*r) => EffectPos::FoundClean,
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_)
        | IrExpr::Local(_, _)
        | IrExpr::Temp(_, _)
        | IrExpr::StackReg(_, _)
        | IrExpr::GetStatic { .. } => EffectPos::NotFoundClean,
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::InstanceOf { expr: operand, .. } => is_before_mutation_position(operand, target),
        IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. } => {
            match is_before_mutation_position(operand, target) {
                EffectPos::FoundClean => EffectPos::FoundClean,
                _ => EffectPos::Blocked,
            }
        }
        IrExpr::BinOp { op, lhs, rhs, .. } => match is_before_mutation_position(lhs, target) {
            EffectPos::FoundClean => EffectPos::FoundClean,
            EffectPos::NotFoundClean => match is_before_mutation_position(rhs, target) {
                EffectPos::FoundClean => EffectPos::FoundClean,
                EffectPos::NotFoundClean => {
                    if matches!(
                        op,
                        crate::types::BinOp::IDiv
                            | crate::types::BinOp::IRem
                            | crate::types::BinOp::LDiv
                            | crate::types::BinOp::LRem
                    ) {
                        EffectPos::Blocked
                    } else {
                        EffectPos::NotFoundClean
                    }
                }
                EffectPos::Blocked => EffectPos::Blocked,
            },
            EffectPos::Blocked => EffectPos::Blocked,
        },
        IrExpr::ArrayLoad { array, index, .. } => {
            match is_before_mutation_position(array, target) {
                EffectPos::FoundClean => EffectPos::FoundClean,
                EffectPos::NotFoundClean => is_before_mutation_position(index, target),
                EffectPos::Blocked => EffectPos::Blocked,
            }
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                match is_before_mutation_position(r, target) {
                    EffectPos::FoundClean => return EffectPos::FoundClean,
                    EffectPos::Blocked => return EffectPos::Blocked,
                    EffectPos::NotFoundClean => {}
                }
            }
            for a in args {
                match is_before_mutation_position(a, target) {
                    EffectPos::FoundClean => return EffectPos::FoundClean,
                    EffectPos::Blocked => return EffectPos::Blocked,
                    EffectPos::NotFoundClean => {}
                }
            }
            EffectPos::Blocked
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                match is_before_mutation_position(a, target) {
                    EffectPos::FoundClean => return EffectPos::FoundClean,
                    EffectPos::Blocked => return EffectPos::Blocked,
                    EffectPos::NotFoundClean => {}
                }
            }
            if expr_has_mutating_effect(e) {
                EffectPos::Blocked
            } else {
                EffectPos::NotFoundClean
            }
        }
        IrExpr::Ternary { cond, .. } => {
            if can_inline_readonly_into_cond(cond, target) {
                EffectPos::FoundClean
            } else {
                EffectPos::Blocked
            }
        }
        _ => EffectPos::Blocked,
    }
}

fn cond_mentions_local(cond: &IrCondition, target: LocalVar) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_mentions_local(lhs, target) || expr_mentions_local(rhs, target)
        }
        IrCondition::IsNull { expr, .. } => expr_mentions_local(expr, target),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_mentions_local(a, target) || cond_mentions_local(b, target)
        }
    }
}

fn expr_mentions_local(e: &IrExpr, target: LocalVar) -> bool {
    match e {
        IrExpr::Local(lv, _) | IrExpr::PostIncLocal { var: lv, .. } => *lv == target,
        IrExpr::BinOp { lhs, rhs, .. } => {
            expr_mentions_local(lhs, target) || expr_mentions_local(rhs, target)
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_mentions_local(operand, target),
        IrExpr::ArrayLoad { array, index, .. } => {
            expr_mentions_local(array, target) || expr_mentions_local(index, target)
        }
        IrExpr::Invoke { receiver, args, .. } => {
            receiver
                .as_ref()
                .is_some_and(|r| expr_mentions_local(r, target))
                || args.iter().any(|a| expr_mentions_local(a, target))
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => args.iter().any(|a| expr_mentions_local(a, target)),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_mentions_local(cond, target)
                || expr_mentions_local(then_expr, target)
                || expr_mentions_local(else_expr, target)
        }
        _ => false,
    }
}

fn cond_mentions_stack(cond: &IrCondition, target: StackReg) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_mentions_stack(lhs, target) || expr_mentions_stack(rhs, target)
        }
        IrCondition::IsNull { expr, .. } => expr_mentions_stack(expr, target),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_mentions_stack(a, target) || cond_mentions_stack(b, target)
        }
    }
}

fn expr_mentions_stack(e: &IrExpr, target: StackReg) -> bool {
    match e {
        IrExpr::StackReg(r, _) => *r == target,
        IrExpr::BinOp { lhs, rhs, .. } => {
            expr_mentions_stack(lhs, target) || expr_mentions_stack(rhs, target)
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_mentions_stack(operand, target),
        IrExpr::ArrayLoad { array, index, .. } => {
            expr_mentions_stack(array, target) || expr_mentions_stack(index, target)
        }
        IrExpr::Invoke { receiver, args, .. } => {
            receiver
                .as_ref()
                .is_some_and(|r| expr_mentions_stack(r, target))
                || args.iter().any(|a| expr_mentions_stack(a, target))
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => args.iter().any(|a| expr_mentions_stack(a, target)),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_mentions_stack(cond, target)
                || expr_mentions_stack(then_expr, target)
                || expr_mentions_stack(else_expr, target)
        }
        _ => false,
    }
}

fn count_temp_uses_expr(e: &IrExpr, counts: &mut HashMap<u32, usize>) {
    match e {
        IrExpr::Temp(id, _) => *counts.entry(*id).or_default() += 1,
        IrExpr::BinOp { lhs, rhs, .. } => {
            count_temp_uses_expr(lhs, counts);
            count_temp_uses_expr(rhs, counts);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => count_temp_uses_expr(operand, counts),
        IrExpr::ArrayLoad { array, index, .. } => {
            count_temp_uses_expr(array, counts);
            count_temp_uses_expr(index, counts);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                count_temp_uses_expr(r, counts);
            }
            for a in args {
                count_temp_uses_expr(a, counts);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                count_temp_uses_expr(a, counts);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            count_temp_uses_cond(cond, counts);
            count_temp_uses_expr(then_expr, counts);
            count_temp_uses_expr(else_expr, counts);
        }
        _ => {}
    }
}

fn count_temp_uses_stmt(s: &IrStmt, counts: &mut HashMap<u32, usize>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => count_temp_uses_expr(value, counts),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            count_temp_uses_expr(array, counts);
            count_temp_uses_expr(index, counts);
            count_temp_uses_expr(value, counts);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            count_temp_uses_expr(receiver, counts);
            count_temp_uses_expr(value, counts);
        }
    }
}

fn count_temp_uses_cond(cond: &IrCondition, counts: &mut HashMap<u32, usize>) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            count_temp_uses_expr(lhs, counts);
            count_temp_uses_expr(rhs, counts);
        }
        IrCondition::IsNull { expr, .. } => count_temp_uses_expr(expr, counts),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            count_temp_uses_cond(a, counts);
            count_temp_uses_cond(b, counts);
        }
    }
}

fn count_temp_uses_term(t: &IrTerminator, counts: &mut HashMap<u32, usize>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => count_temp_uses_cond(cond, counts),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => count_temp_uses_expr(expr, counts),
        _ => {}
    }
}

fn substitute_temp_expr(e: &mut IrExpr, tid: u32, repl: &IrExpr) {
    if let IrExpr::Temp(id, _) = e
        && *id == tid
    {
        *e = repl.clone();
        return;
    }
    rewrite_child_exprs(e, &mut |child| substitute_temp_expr(child, tid, repl));
}

fn substitute_temp_stmt(s: &mut IrStmt, tid: u32, repl: &IrExpr) {
    rewrite_stmt_exprs(s, &mut |e| substitute_temp_expr(e, tid, repl));
}

fn substitute_temp_term(t: &mut IrTerminator, tid: u32, repl: &IrExpr) {
    rewrite_term_exprs(t, &mut |e| substitute_temp_expr(e, tid, repl));
}

fn rewrite_child_exprs(e: &mut IrExpr, f: &mut impl FnMut(&mut IrExpr)) {
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => f(operand),
        IrExpr::ArrayLoad { array, index, .. } => {
            f(array);
            f(index);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                f(r);
            }
            for a in args {
                f(a);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                f(a);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            rewrite_cond_children(cond, f);
            f(then_expr);
            f(else_expr);
        }
        _ => {}
    }
}

fn rewrite_cond_children(cond: &mut IrCondition, f: &mut impl FnMut(&mut IrExpr)) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            f(lhs);
            f(rhs);
        }
        IrCondition::IsNull { expr, .. } => f(expr),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            rewrite_cond_children(a, f);
            rewrite_cond_children(b, f);
        }
    }
}

fn rewrite_expr_bottom_up(e: &mut IrExpr, f: &mut impl FnMut(&mut IrExpr)) {
    rewrite_child_exprs(e, &mut |child| rewrite_expr_bottom_up(child, f));
    f(e);
}

fn rewrite_stmt_exprs(s: &mut IrStmt, f: &mut impl FnMut(&mut IrExpr)) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => rewrite_expr_bottom_up(value, f),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            rewrite_expr_bottom_up(array, f);
            rewrite_expr_bottom_up(index, f);
            rewrite_expr_bottom_up(value, f);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            rewrite_expr_bottom_up(receiver, f);
            rewrite_expr_bottom_up(value, f);
        }
    }
}

fn rewrite_cond_exprs(cond: &mut IrCondition, f: &mut impl FnMut(&mut IrExpr)) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            rewrite_expr_bottom_up(lhs, f);
            rewrite_expr_bottom_up(rhs, f);
        }
        IrCondition::IsNull { expr, .. } => rewrite_expr_bottom_up(expr, f),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            rewrite_cond_exprs(a, f);
            rewrite_cond_exprs(b, f);
        }
    }
}

fn rewrite_term_exprs(t: &mut IrTerminator, f: &mut impl FnMut(&mut IrExpr)) {
    match t {
        IrTerminator::CondBranch { cond, .. } => rewrite_cond_exprs(cond, f),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => rewrite_expr_bottom_up(expr, f),
        _ => {}
    }
}

/// Remove stores whose values cannot reach a read, preserving observable right-hand sides.
pub fn prune_unused_assignments(method: &mut IrMethod, hierarchy: &ClassHierarchy) {
    dead_stores::prune(&mut method.blocks, &method.class_name, hierarchy);
    prune_unused_declarations(method);
}

/// Removes locals and stack registers that are no longer referenced anywhere in the method
/// (e.g. exception variables from stripped `RuntimeException` handlers or eliminated ZKM flow flags).
fn prune_unused_declarations(method: &mut IrMethod) {
    let mut used_locals: BTreeSet<LocalVar> = BTreeSet::new();
    let mut used_stacks: BTreeSet<StackReg> = BTreeSet::new();

    for b in &method.blocks {
        if b.is_handler_entry {
            used_stacks.insert(StackReg {
                slot: 0,
                bucket: crate::types::TypeBucket::Ref,
            });
        }
        for s in &b.stmts {
            match s {
                IrStmt::AssignLocal { dst, .. } => {
                    used_locals.insert(*dst);
                }
                IrStmt::AssignStackReg { reg, .. } => {
                    used_stacks.insert(*reg);
                }
                _ => {}
            }
            collect_used_vars_stmt(s, &mut used_locals, &mut used_stacks);
        }
        collect_used_vars_term(&b.terminator, &mut used_locals, &mut used_stacks);
    }

    method.locals.retain(|k, _| used_locals.contains(k));
    method.stack_regs.retain(|k, _| used_stacks.contains(k));
}

fn collect_used_vars_expr(
    e: &IrExpr,
    locals: &mut BTreeSet<LocalVar>,
    stacks: &mut BTreeSet<StackReg>,
) {
    match e {
        IrExpr::Local(lv, _) | IrExpr::PostIncLocal { var: lv, .. } => {
            locals.insert(*lv);
        }
        IrExpr::StackReg(r, _) => {
            stacks.insert(*r);
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_used_vars_expr(lhs, locals, stacks);
            collect_used_vars_expr(rhs, locals, stacks);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            collect_used_vars_expr(operand, locals, stacks);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_used_vars_expr(array, locals, stacks);
            collect_used_vars_expr(index, locals, stacks);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_used_vars_expr(r, locals, stacks);
            }
            for a in args {
                collect_used_vars_expr(a, locals, stacks);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_used_vars_expr(a, locals, stacks);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_used_vars_cond(cond, locals, stacks);
            collect_used_vars_expr(then_expr, locals, stacks);
            collect_used_vars_expr(else_expr, locals, stacks);
        }
        _ => {}
    }
}

fn collect_used_vars_stmt(
    s: &IrStmt,
    locals: &mut BTreeSet<LocalVar>,
    stacks: &mut BTreeSet<StackReg>,
) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_used_vars_expr(value, locals, stacks),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_used_vars_expr(array, locals, stacks);
            collect_used_vars_expr(index, locals, stacks);
            collect_used_vars_expr(value, locals, stacks);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_used_vars_expr(receiver, locals, stacks);
            collect_used_vars_expr(value, locals, stacks);
        }
    }
}

fn collect_used_vars_cond(
    cond: &IrCondition,
    locals: &mut BTreeSet<LocalVar>,
    stacks: &mut BTreeSet<StackReg>,
) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_used_vars_expr(lhs, locals, stacks);
            collect_used_vars_expr(rhs, locals, stacks);
        }
        IrCondition::IsNull { expr, .. } => collect_used_vars_expr(expr, locals, stacks),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_used_vars_cond(a, locals, stacks);
            collect_used_vars_cond(b, locals, stacks);
        }
    }
}

fn collect_used_vars_term(
    t: &IrTerminator,
    locals: &mut BTreeSet<LocalVar>,
    stacks: &mut BTreeSet<StackReg>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_used_vars_cond(cond, locals, stacks),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_used_vars_expr(expr, locals, stacks),
        _ => {}
    }
}

/// A local the mapping names is a variable of the original source: keep it, and its name,
/// instead of inlining it away.
fn is_mapped_local(
    slot_names: &BTreeMap<u16, String>,
    slot_origins: &BTreeMap<u16, u16>,
    lv: LocalVar,
) -> bool {
    let slot = slot_origins.get(&lv.slot).copied().unwrap_or(lv.slot);
    slot_names.contains_key(&slot)
}

/// Inlines single-use non-param local variables and intra-block stack registers (`$sN`),
/// and removes dead pure local assignments.
fn inline_single_use_locals_and_stacks(method: &mut IrMethod) -> bool {
    let mut changed = false;

    let mut param_vars: HashSet<LocalVar> = HashSet::new();
    for p in &method.params {
        param_vars.insert(LocalVar {
            slot: p.slot,
            bucket: p.ir_type.bucket(),
        });
    }

    // Count global writes and reads per LocalVar and per StackReg across the whole method
    let mut local_writes: HashMap<LocalVar, usize> = HashMap::new();
    let mut local_reads: HashMap<LocalVar, usize> = HashMap::new();
    let mut stack_writes: HashMap<StackReg, usize> = HashMap::new();
    let mut stack_reads: HashMap<StackReg, usize> = HashMap::new();

    for b in &method.blocks {
        if b.is_handler_entry {
            *stack_writes
                .entry(StackReg {
                    slot: 0,
                    bucket: crate::types::TypeBucket::Ref,
                })
                .or_default() += 1;
        }
        for s in &b.stmts {
            match s {
                IrStmt::AssignLocal { dst, .. } => *local_writes.entry(*dst).or_default() += 1,
                IrStmt::AssignStackReg { reg, .. } => *stack_writes.entry(*reg).or_default() += 1,
                _ => {}
            }
            count_local_reads_stmt(s, &mut local_reads);
            count_stack_reads_stmt(s, &mut stack_reads);
        }
        count_local_reads_term(&b.terminator, &mut local_reads);
        count_stack_reads_term(&b.terminator, &mut stack_reads);
    }
    let _ = &stack_writes;

    // Compute per-block `live_out` for `StackReg`s via backward dataflow so reused intra-block
    // stack registers (e.g. `$s0_r` / `$s1_i` across multiple `if` blocks) inline cleanly once
    // ternary diamonds have merged.
    let stack_live_out = compute_stack_reg_live_out(method);

    for (bi, b) in method.blocks.iter_mut().enumerate() {
        // 1. Delete no-op self-assignments (`$s0 = $s0`, `var = var`) and dead pure local/stack assignments
        let mut next_stmts = Vec::with_capacity(b.stmts.len());
        for s in b.stmts.drain(..) {
            if let IrStmt::AssignLocal {
                dst,
                value: IrExpr::Local(src, _),
            } = &s
                && dst == src
            {
                changed = true;
                continue;
            }
            if let IrStmt::AssignStackReg {
                reg,
                value: IrExpr::StackReg(src, _),
                ..
            } = &s
                && reg == src
            {
                changed = true;
                continue;
            }
            if let IrStmt::AssignLocal { dst, value } = &s
                && !param_vars.contains(dst)
                && local_reads.get(dst).copied().unwrap_or(0) == 0
            {
                changed = true;
                if expr_has_side_effect(value) {
                    next_stmts.push(IrStmt::Expr(value.clone()));
                }
                continue;
            }
            if let IrStmt::AssignStackReg { reg, value, .. } = &s
                && stack_reads.get(reg).copied().unwrap_or(0) == 0
            {
                changed = true;
                if expr_has_side_effect(value) {
                    next_stmts.push(IrStmt::Expr(value.clone()));
                }
                continue;
            }
            next_stmts.push(s);
        }
        b.stmts = next_stmts;

        // 2. Inline single-write, single-read non-param locals into the very next statement/terminator
        let mut i = 0;
        while i < b.stmts.len() {
            let candidate = if let IrStmt::AssignLocal { dst, value } = &b.stmts[i] {
                if !param_vars.contains(dst)
                    && !is_mapped_local(&method.slot_names, &method.slot_origins, *dst)
                    && local_writes.get(dst).copied().unwrap_or(0) == 1
                    && local_reads.get(dst).copied().unwrap_or(0) == 1
                    && !matches!(value, IrExpr::Alloc(_))
                    && expr_complexity(value) <= 6
                {
                    Some((*dst, value.clone()))
                } else {
                    None
                }
            } else {
                None
            };

            let Some((lv, val)) = candidate else {
                i += 1;
                continue;
            };

            // Only inline into immediately-following statement or terminator (keeps readability high & order exact)
            if i + 1 < b.stmts.len() {
                let mut next_reads = HashMap::new();
                count_local_reads_stmt(&b.stmts[i + 1], &mut next_reads);
                if next_reads.get(&lv).copied().unwrap_or(0) == 1
                    && (!expr_has_side_effect(&val)
                        || can_inline_local_into_stmt(&b.stmts[i + 1], lv))
                {
                    rewrite_stmt_exprs(&mut b.stmts[i + 1], &mut |e| {
                        if let IrExpr::Local(l, _) = e
                            && *l == lv
                        {
                            *e = val.clone();
                        }
                    });
                    b.stmts.remove(i);
                    changed = true;
                    continue;
                }
            } else {
                let mut term_reads = HashMap::new();
                count_local_reads_term(&b.terminator, &mut term_reads);
                if term_reads.get(&lv).copied().unwrap_or(0) == 1 && !expr_has_side_effect(&val) {
                    rewrite_term_exprs(&mut b.terminator, &mut |e| {
                        if let IrExpr::Local(l, _) = e
                            && *l == lv
                        {
                            *e = val.clone();
                        }
                    });
                    b.stmts.remove(i);
                    changed = true;
                    continue;
                }
            }

            i += 1;
        }

        // 3. Inline single-use intra-block stack registers (including across non-conflicting
        //    intervening statements AND adjacent effectful expressions in first-effect position)
        let mut i = 0;
        while i < b.stmts.len() {
            let candidate = if let IrStmt::AssignStackReg { reg, value, .. } = &b.stmts[i] {
                if !matches!(value, IrExpr::Alloc(_)) {
                    Some((*reg, value.clone()))
                } else {
                    None
                }
            } else {
                None
            };
            let Some((reg, val)) = candidate else {
                i += 1;
                continue;
            };
            let val_has_effect = expr_has_side_effect(&val);

            // Scan forward to locate a single read of `reg` before any overwrite or block exit
            let mut consumer_stmt: Option<usize> = None;
            let mut killed_in_block = false;
            let mut multi_use = false;
            for j in (i + 1)..b.stmts.len() {
                let mut reads = HashMap::new();
                count_stack_reads_stmt(&b.stmts[j], &mut reads);
                let rc = reads.get(&reg).copied().unwrap_or(0);
                if rc > 0 {
                    if consumer_stmt.is_some() || rc > 1 {
                        multi_use = true;
                        break;
                    }
                    consumer_stmt = Some(j);
                }
                if matches!(&b.stmts[j], IrStmt::AssignStackReg { reg: r2, .. } if *r2 == reg) {
                    killed_in_block = true;
                    break;
                }
            }

            if multi_use {
                i += 1;
                continue;
            }

            if let Some(j) = consumer_stmt {
                let mut term_reads = HashMap::new();
                if !killed_in_block {
                    count_stack_reads_term(&b.terminator, &mut term_reads);
                }
                let dead_after = killed_in_block
                    || (!stack_live_out[bi].contains(&reg)
                        && term_reads.get(&reg).copied().unwrap_or(0) == 0);
                let motion_ok = dead_after
                    && if val_has_effect {
                        j == i + 1
                            && (can_inline_effectful_into_stmt(
                                &b.stmts[j],
                                EffectTarget::Stack(reg),
                            ) || (b.exception_edges.is_empty()
                                && !expr_has_mutating_effect(&val)
                                && can_inline_readonly_into_stmt(
                                    &b.stmts[j],
                                    EffectTarget::Stack(reg),
                                )))
                    } else {
                        j == i + 1
                            || (!b.stmts[(i + 1)..j]
                                .iter()
                                .any(|s| stmt_blocks_motion(&val, s))
                                && !stmt_postinc_mutates_local_in(&b.stmts[j], &val))
                    };
                if motion_ok {
                    rewrite_stmt_exprs(&mut b.stmts[j], &mut |e| {
                        if let IrExpr::StackReg(r, _) = e
                            && *r == reg
                        {
                            *e = val.clone();
                        }
                    });
                    b.stmts.remove(i);
                    changed = true;
                    continue;
                }
            } else if !killed_in_block && !stack_live_out[bi].contains(&reg) {
                let mut term_reads = HashMap::new();
                count_stack_reads_term(&b.terminator, &mut term_reads);
                let motion_ok = term_reads.get(&reg).copied().unwrap_or(0) == 1
                    && if val_has_effect {
                        i + 1 == b.stmts.len()
                            && (can_inline_effectful_into_term(
                                &b.terminator,
                                EffectTarget::Stack(reg),
                            ) || (b.exception_edges.is_empty()
                                && !expr_has_mutating_effect(&val)
                                && can_inline_readonly_into_term(
                                    &b.terminator,
                                    EffectTarget::Stack(reg),
                                )))
                    } else {
                        !b.stmts[(i + 1)..]
                            .iter()
                            .any(|s| stmt_blocks_motion(&val, s))
                    };
                if motion_ok {
                    rewrite_term_exprs(&mut b.terminator, &mut |e| {
                        if let IrExpr::StackReg(r, _) = e
                            && *r == reg
                        {
                            *e = val.clone();
                        }
                    });
                    b.stmts.remove(i);
                    changed = true;
                    continue;
                }
            }
            i += 1;
        }
    }

    changed
}

fn compute_stack_reg_live_out(method: &IrMethod) -> Vec<HashSet<StackReg>> {
    let n = method.blocks.len();
    if n == 0 {
        return Vec::new();
    }
    let block_idx: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();

    let mut use_b: Vec<HashSet<StackReg>> = vec![HashSet::new(); n];
    let mut def_b: Vec<HashSet<StackReg>> = vec![HashSet::new(); n];
    for (bi, b) in method.blocks.iter().enumerate() {
        if b.is_handler_entry {
            def_b[bi].insert(StackReg {
                slot: 0,
                bucket: crate::types::TypeBucket::Ref,
            });
        }
        for s in &b.stmts {
            let mut reads = HashMap::new();
            count_stack_reads_stmt(s, &mut reads);
            for r in reads.into_keys() {
                if !def_b[bi].contains(&r) {
                    use_b[bi].insert(r);
                }
            }
            if let IrStmt::AssignStackReg { reg, .. } = s {
                def_b[bi].insert(*reg);
            }
        }
        let mut treads = HashMap::new();
        count_stack_reads_term(&b.terminator, &mut treads);
        for r in treads.into_keys() {
            if !def_b[bi].contains(&r) {
                use_b[bi].insert(r);
            }
        }
    }

    let mut live_in: Vec<HashSet<StackReg>> = use_b.clone();
    let mut live_out: Vec<HashSet<StackReg>> = vec![HashSet::new(); n];
    loop {
        let mut changed = false;
        for bi in (0..n).rev() {
            for succ_id in method.blocks[bi].terminator.successors() {
                if let Some(&si) = block_idx.get(&succ_id) {
                    for &r in &live_in[si] {
                        if live_out[bi].insert(r) {
                            changed = true;
                        }
                    }
                }
            }
            for &r in &live_out[bi] {
                if !def_b[bi].contains(&r) && live_in[bi].insert(r) {
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    live_out
}

fn is_strictly_narrower_ref(sub: &IrType, sup: &IrType, hierarchy: &ClassHierarchy) -> bool {
    if sub == sup {
        return false;
    }
    match (sub, sup) {
        (IrType::Ref(c_sub), IrType::Ref(c_sup)) => {
            c_sub != c_sup && hierarchy.is_subclass(c_sub, c_sup)
        }
        (IrType::Array(_), IrType::Ref(c_sup)) => c_sup == "java/lang/Object",
        _ => false,
    }
}

/// Splits non-param reference locals widened to `java/lang/Object` when a basic block assigns a
/// narrower concrete reference type (`JFile`, `JThread`, `JFileOutputStream`, `class_X`, etc.)
/// whose lifetime is completely contained within that block (eliminating `(requireNonNull(var3) as JFile)` casts!).
/// Splits `java/lang/Object`-widened non-parameter reference locals into separate typed locals
/// whenever the JVM compiler reused the same local slot for disjoint live ranges (webs) with
/// concrete types. Uses full CFG reaching-definitions (including conservative exception-edge
/// propagation) + union-find over def-use chains.
fn split_reused_ref_locals(method: &mut IrMethod, hierarchy: &ClassHierarchy) {
    let mut param_vars: HashSet<LocalVar> = HashSet::new();
    for p in &method.params {
        param_vars.insert(LocalVar {
            slot: p.slot,
            bucket: p.ir_type.bucket(),
        });
    }

    let wide_ref_locals: Vec<(LocalVar, IrType)> = method
        .locals
        .iter()
        .filter(|(lv, ty)| {
            !param_vars.contains(lv)
                && lv.bucket == crate::types::TypeBucket::Ref
                && matches!(ty, IrType::Ref(_))
        })
        .map(|(lv, ty)| (*lv, ty.clone()))
        .collect();

    if wide_ref_locals.is_empty() || method.blocks.is_empty() {
        return;
    }

    let mut next_slot = method
        .locals
        .keys()
        .map(|lv| lv.slot)
        .chain(method.params.iter().map(|p| p.slot))
        .max()
        .unwrap_or(0)
        .saturating_add(1);

    let block_idx: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let n_blocks = method.blocks.len();

    for (lv, orig_ty) in wide_ref_locals {
        // 1. Collect all definitions of `lv` across the method
        let mut def_tys: Vec<IrType> = Vec::new();
        let mut def_at: HashMap<(usize, usize), usize> = HashMap::new();
        let mut block_defs: Vec<Vec<usize>> = vec![Vec::new(); n_blocks];

        for (bi, b) in method.blocks.iter().enumerate() {
            for (si, s) in b.stmts.iter().enumerate() {
                if let IrStmt::AssignLocal { dst, value } = s
                    && *dst == lv
                {
                    let val_ty = match value {
                        IrExpr::Local(other, _) => method
                            .locals
                            .get(other)
                            .cloned()
                            .unwrap_or_else(|| value.ty()),
                        _ => value.ty(),
                    };
                    let id = def_tys.len();
                    def_tys.push(val_ty);
                    def_at.insert((bi, si), id);
                    block_defs[bi].push(id);
                }
            }
        }

        if def_tys.len() <= 1 {
            continue;
        }
        let undef_id = def_tys.len();

        // 2. Forward reaching-definitions dataflow over CFG (normal + exception edges)
        let mut in_defs: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n_blocks];
        in_defs[0].insert(undef_id);

        loop {
            let mut changed = false;
            for bi in 0..n_blocks {
                let out_normal: BTreeSet<usize> = if let Some(&last_d) = block_defs[bi].last() {
                    let mut s = BTreeSet::new();
                    s.insert(last_d);
                    s
                } else {
                    in_defs[bi].clone()
                };

                for succ_id in method.blocks[bi].terminator.successors() {
                    if let Some(&si) = block_idx.get(&succ_id) {
                        for &d in &out_normal {
                            if in_defs[si].insert(d) {
                                changed = true;
                            }
                        }
                    }
                }

                if !method.blocks[bi].exception_edges.is_empty() {
                    // Any definition active on entry OR executed inside block `bi` may reach an
                    // exception handler attached to `bi`.
                    let mut out_ex = in_defs[bi].clone();
                    for &d in &block_defs[bi] {
                        out_ex.insert(d);
                    }
                    for edge in &method.blocks[bi].exception_edges {
                        if let Some(&hi) = block_idx.get(&edge.handler_block) {
                            for &d in &out_ex {
                                if in_defs[hi].insert(d) {
                                    changed = true;
                                }
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }

        // 3. Union-Find over definitions that jointly reach any use site
        let mut parent: Vec<usize> = (0..def_tys.len()).collect();
        fn uf_find(parent: &mut [usize], mut x: usize) -> usize {
            while parent[x] != x {
                parent[x] = parent[parent[x]];
                x = parent[x];
            }
            x
        }
        fn uf_union(parent: &mut [usize], a: usize, b: usize) {
            let ra = uf_find(parent, a);
            let rb = uf_find(parent, b);
            if ra != rb {
                parent[rb] = ra;
            }
        }

        let mut stmt_use_rep: HashMap<(usize, usize), usize> = HashMap::new();
        let mut term_use_rep: HashMap<usize, usize> = HashMap::new();
        let mut tainted_defs: HashSet<usize> = HashSet::new();

        for (bi, b) in method.blocks.iter().enumerate() {
            let mut cur = in_defs[bi].clone();
            for (si, s) in b.stmts.iter().enumerate() {
                let mut reads = HashMap::new();
                count_local_reads_stmt(s, &mut reads);
                if reads.contains_key(&lv) {
                    let real: Vec<usize> =
                        cur.iter().copied().filter(|&d| d < def_tys.len()).collect();
                    let has_undef = cur.contains(&undef_id);
                    if let Some(&first) = real.first() {
                        for &d in &real[1..] {
                            uf_union(&mut parent, first, d);
                        }
                        if has_undef {
                            tainted_defs.insert(first);
                        }
                        stmt_use_rep.insert((bi, si), first);
                    }
                }
                if let Some(&d) = def_at.get(&(bi, si)) {
                    cur.clear();
                    cur.insert(d);
                }
            }
            let mut term_reads = HashMap::new();
            count_local_reads_term(&b.terminator, &mut term_reads);
            if term_reads.contains_key(&lv) {
                let real: Vec<usize> = cur.iter().copied().filter(|&d| d < def_tys.len()).collect();
                let has_undef = cur.contains(&undef_id);
                if let Some(&first) = real.first() {
                    for &d in &real[1..] {
                        uf_union(&mut parent, first, d);
                    }
                    if has_undef {
                        tainted_defs.insert(first);
                    }
                    term_use_rep.insert(bi, first);
                }
            }
        }

        // 4. Compute each web's merged type (ignoring `Null`) and taint status
        let mut web_defs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for d in 0..def_tys.len() {
            let r = uf_find(&mut parent, d);
            web_defs.entry(r).or_default().push(d);
        }
        if web_defs.len() <= 1 {
            continue;
        }
        let mut tainted_roots: HashSet<usize> = HashSet::new();
        for d in tainted_defs {
            tainted_roots.insert(uf_find(&mut parent, d));
        }

        // Map each concrete, untainted web root -> (fresh LocalVar, concrete IrType)
        let mut root_to_var: HashMap<usize, (LocalVar, IrType)> = HashMap::new();
        for (root, d_list) in &web_defs {
            if tainted_roots.contains(root) {
                continue;
            }
            let mut merged: Option<IrType> = None;
            for &d in d_list {
                let ty = &def_tys[d];
                if matches!(ty, IrType::Null) {
                    continue;
                }
                merged = Some(match merged {
                    None => ty.clone(),
                    Some(cur) => merge_ref_ir_types(&cur, ty, hierarchy),
                });
            }
            if let Some(concrete_ty) = merged {
                if is_strictly_narrower_ref(&concrete_ty, &orig_ty, hierarchy) {
                    let fresh = LocalVar {
                        slot: next_slot,
                        bucket: crate::types::TypeBucket::Ref,
                    };
                    next_slot = next_slot.saturating_add(1);
                    // the new slot still holds the source variable, so it keeps that name
                    let origin = method
                        .slot_origins
                        .get(&lv.slot)
                        .copied()
                        .unwrap_or(lv.slot);
                    method.slot_origins.insert(fresh.slot, origin);
                    method.locals.insert(fresh, concrete_ty.clone());
                    root_to_var.insert(*root, (fresh, concrete_ty));
                }
            }
        }

        if root_to_var.is_empty() {
            continue;
        }

        // 5. Rewrite uses (stmts + terminators) and defs belonging to split webs
        for (bi, b) in method.blocks.iter_mut().enumerate() {
            for (si, s) in b.stmts.iter_mut().enumerate() {
                if let Some(&rep) = stmt_use_rep.get(&(bi, si)) {
                    let root = uf_find(&mut parent, rep);
                    if let Some((fresh, concrete_ty)) = root_to_var.get(&root) {
                        rewrite_stmt_exprs(s, &mut |e| {
                            if let IrExpr::Local(l, ty) = e
                                && *l == lv
                            {
                                *l = *fresh;
                                *ty = concrete_ty.clone();
                            }
                        });
                    }
                }
                if let Some(&d) = def_at.get(&(bi, si)) {
                    let root = uf_find(&mut parent, d);
                    if let Some((fresh, _)) = root_to_var.get(&root)
                        && let IrStmt::AssignLocal { dst, .. } = s
                    {
                        *dst = *fresh;
                    }
                }
            }
            if let Some(&rep) = term_use_rep.get(&bi) {
                let root = uf_find(&mut parent, rep);
                if let Some((fresh, concrete_ty)) = root_to_var.get(&root) {
                    rewrite_term_exprs(&mut b.terminator, &mut |e| {
                        if let IrExpr::Local(l, ty) = e
                            && *l == lv
                        {
                            *l = *fresh;
                            *ty = concrete_ty.clone();
                        }
                    });
                }
            }
        }
    }
}

fn expr_complexity(e: &IrExpr) -> usize {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_)
        | IrExpr::Local(_, _)
        | IrExpr::Temp(_, _)
        | IrExpr::StackReg(_, _)
        | IrExpr::GetStatic { .. }
        | IrExpr::PostIncStatic { .. }
        | IrExpr::PostIncLocal { .. }
        | IrExpr::Alloc(_) => 1,
        IrExpr::BinOp { lhs, rhs, .. } => 1 + expr_complexity(lhs) + expr_complexity(rhs),
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => 1 + expr_complexity(operand),
        IrExpr::ArrayLoad { array, index, .. } => {
            1 + expr_complexity(array) + expr_complexity(index)
        }
        IrExpr::Invoke { receiver, args, .. } => {
            1 + receiver.as_ref().map_or(0, |r| expr_complexity(r))
                + args.iter().map(expr_complexity).sum::<usize>()
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => 1 + args.iter().map(expr_complexity).sum::<usize>(),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => 1 + cond_complexity(cond) + expr_complexity(then_expr) + expr_complexity(else_expr),
    }
}

fn cond_complexity(cond: &IrCondition) -> usize {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            1 + expr_complexity(lhs) + expr_complexity(rhs)
        }
        IrCondition::IsNull { expr, .. } => 1 + expr_complexity(expr),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            1 + cond_complexity(a) + cond_complexity(b)
        }
    }
}

fn can_inline_local_into_stmt(stmt: &IrStmt, lv: LocalVar) -> bool {
    match stmt {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value) => matches!(value, IrExpr::Local(l, _) if *l == lv),
        _ => false,
    }
}

/// Whether nothing reads local `lv` after `blocks[bi].stmts[k]` before assigning it again, along
/// normal flow or into an exception handler.
fn local_dead_after(method: &IrMethod, bi: usize, k: usize, lv: LocalVar) -> bool {
    let reads = |s: &IrStmt| {
        let mut c = HashMap::new();
        count_local_reads_stmt(s, &mut c);
        c.contains_key(&lv)
    };
    let reads_term = |t: &IrTerminator| {
        let mut c = HashMap::new();
        count_local_reads_term(t, &mut c);
        c.contains_key(&lv)
    };
    let defines = |s: &IrStmt| matches!(s, IrStmt::AssignLocal { dst, .. } if *dst == lv);
    let index: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    // Whether `lv` is live on entry to each block (a read before any assignment, or live after).
    let mut live_in = vec![false; method.blocks.len()];
    loop {
        let mut changed = false;
        for (i, b) in method.blocks.iter().enumerate().rev() {
            let live_out = b
                .terminator
                .successors()
                .iter()
                .chain(b.exception_edges.iter().map(|e| &e.handler_block))
                .any(|s| index.get(s).is_some_and(|&si| live_in[si]));
            let mut live = live_out || reads_term(&b.terminator);
            for s in b.stmts.iter().rev() {
                if defines(s) {
                    live = false;
                }
                if reads(s) {
                    live = true;
                }
            }
            // An exception may leave the block before any assignment in it.
            let handler_live = b
                .exception_edges
                .iter()
                .any(|e| index.get(&e.handler_block).is_some_and(|&si| live_in[si]));
            live |= handler_live;
            if live && !live_in[i] {
                live_in[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let b = &method.blocks[bi];
    if b.exception_edges
        .iter()
        .any(|e| index.get(&e.handler_block).is_some_and(|&si| live_in[si]))
    {
        return false;
    }
    for s in &b.stmts[k + 1..] {
        if reads(s) {
            return false;
        }
        if defines(s) {
            return true;
        }
    }
    !reads_term(&b.terminator)
        && !b
            .terminator
            .successors()
            .iter()
            .any(|s| index.get(s).is_some_and(|&si| live_in[si]))
}

fn count_local_reads_expr(e: &IrExpr, counts: &mut HashMap<LocalVar, usize>) {
    match e {
        IrExpr::Local(lv, _) | IrExpr::PostIncLocal { var: lv, .. } => {
            *counts.entry(*lv).or_default() += 1
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            count_local_reads_expr(lhs, counts);
            count_local_reads_expr(rhs, counts);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => count_local_reads_expr(operand, counts),
        IrExpr::ArrayLoad { array, index, .. } => {
            count_local_reads_expr(array, counts);
            count_local_reads_expr(index, counts);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                count_local_reads_expr(r, counts);
            }
            for a in args {
                count_local_reads_expr(a, counts);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                count_local_reads_expr(a, counts);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            count_local_reads_cond(cond, counts);
            count_local_reads_expr(then_expr, counts);
            count_local_reads_expr(else_expr, counts);
        }
        _ => {}
    }
}

fn count_local_reads_stmt(s: &IrStmt, counts: &mut HashMap<LocalVar, usize>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => count_local_reads_expr(value, counts),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            count_local_reads_expr(array, counts);
            count_local_reads_expr(index, counts);
            count_local_reads_expr(value, counts);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            count_local_reads_expr(receiver, counts);
            count_local_reads_expr(value, counts);
        }
    }
}

fn count_local_reads_cond(cond: &IrCondition, counts: &mut HashMap<LocalVar, usize>) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            count_local_reads_expr(lhs, counts);
            count_local_reads_expr(rhs, counts);
        }
        IrCondition::IsNull { expr, .. } => count_local_reads_expr(expr, counts),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            count_local_reads_cond(a, counts);
            count_local_reads_cond(b, counts);
        }
    }
}

fn count_local_reads_term(t: &IrTerminator, counts: &mut HashMap<LocalVar, usize>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => count_local_reads_cond(cond, counts),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => count_local_reads_expr(expr, counts),
        _ => {}
    }
}

fn count_stack_reads_expr(e: &IrExpr, counts: &mut HashMap<StackReg, usize>) {
    match e {
        IrExpr::StackReg(r, _) => *counts.entry(*r).or_default() += 1,
        IrExpr::BinOp { lhs, rhs, .. } => {
            count_stack_reads_expr(lhs, counts);
            count_stack_reads_expr(rhs, counts);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => count_stack_reads_expr(operand, counts),
        IrExpr::ArrayLoad { array, index, .. } => {
            count_stack_reads_expr(array, counts);
            count_stack_reads_expr(index, counts);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                count_stack_reads_expr(r, counts);
            }
            for a in args {
                count_stack_reads_expr(a, counts);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                count_stack_reads_expr(a, counts);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            count_stack_reads_cond(cond, counts);
            count_stack_reads_expr(then_expr, counts);
            count_stack_reads_expr(else_expr, counts);
        }
        _ => {}
    }
}

fn count_stack_reads_stmt(s: &IrStmt, counts: &mut HashMap<StackReg, usize>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => count_stack_reads_expr(value, counts),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            count_stack_reads_expr(array, counts);
            count_stack_reads_expr(index, counts);
            count_stack_reads_expr(value, counts);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            count_stack_reads_expr(receiver, counts);
            count_stack_reads_expr(value, counts);
        }
    }
}

fn count_stack_reads_cond(cond: &IrCondition, counts: &mut HashMap<StackReg, usize>) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            count_stack_reads_expr(lhs, counts);
            count_stack_reads_expr(rhs, counts);
        }
        IrCondition::IsNull { expr, .. } => count_stack_reads_expr(expr, counts),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            count_stack_reads_cond(a, counts);
            count_stack_reads_cond(b, counts);
        }
    }
}

fn count_stack_reads_term(t: &IrTerminator, counts: &mut HashMap<StackReg, usize>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => count_stack_reads_cond(cond, counts),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => count_stack_reads_expr(expr, counts),
        _ => {}
    }
}

/// Collapses `const $t = new Int32Array(N); arrayPut($t, 0, v0); arrayPut($t, 1, v1); ...`
/// into a single `IrExpr::ArrayInit { elem, elements }` literal (e.g. `new Int32Array([-1, -1, ...])`).
fn fold_array_initializers(method: &mut IrMethod) -> bool {
    let mut changed = false;
    for b in &mut method.blocks {
        for i in (0..b.stmts.len()).rev() {
            let (defs, following) = b.stmts.split_at_mut(i + 1);
            let folded = fold_array_stores(&mut defs[i], following);
            if folded > 0 {
                b.stmts.drain(i + 1..i + 1 + folded);
                changed = true;
            }
        }
    }
    changed
}

/// Later passes inline completed rows, exposing more consecutive stores into the parent literal.
fn fold_array_stores(def: &mut IrStmt, following: &[IrStmt]) -> usize {
    use crate::types::ArrayElemType;

    let IrStmt::AssignTemp {
        id, value: init, ..
    } = def
    else {
        return 0;
    };
    if !matches!(following.first(), Some(IrStmt::ArrayStore { array: IrExpr::Temp(dst, _), .. }) if dst == id)
    {
        return 0;
    }
    let (elem, mut elements) = match init {
        IrExpr::NewArray { elem, length } => {
            let IrExpr::IntConst(len @ 1..=512) = **length else {
                return 0;
            };
            let default = match elem {
                ArrayElemType::Long => IrExpr::LongConst(0),
                ArrayElemType::Float => IrExpr::FloatConst(0.0),
                ArrayElemType::Double => IrExpr::DoubleConst(0.0),
                ArrayElemType::Ref(_) | ArrayElemType::Array(_) => IrExpr::Null,
                _ => IrExpr::IntConst(0),
            };
            (elem.clone(), vec![default; len as usize])
        }
        IrExpr::ArrayInit { elem, elements } => (elem.clone(), elements.clone()),
        _ => return 0,
    };

    // The literal evaluates in index order. Keep every non-atom (including reads of mutable
    // state) in its original order and never discard its evaluation on a repeated store.
    let mut last_ordered = elements.iter().rposition(|el| !el.is_pure_atom());
    let mut written = HashSet::new();
    let mut folded = 0;
    for stmt in following {
        let IrStmt::ArrayStore {
            array: IrExpr::Temp(dst, _),
            index: IrExpr::IntConst(index),
            value,
            ..
        } = stmt
        else {
            break;
        };
        let index = *index as usize;
        if dst != id || index >= elements.len() || !elements[index].is_pure_atom() {
            break;
        }
        let mut uses = HashMap::new();
        count_temp_uses_expr(value, &mut uses);
        if uses.contains_key(id) {
            break;
        }
        if !value.is_pure_atom() {
            if last_ordered.is_some_and(|last| index <= last) {
                break;
            }
            last_ordered = Some(index);
        }
        elements[index] = value.clone();
        written.insert(index);
        folded += 1;
    }

    // Avoid expanding a large, sparse allocation just to print its default values.
    if folded == 0
        || (matches!(init, IrExpr::NewArray { .. })
            && elements.len() > 32
            && written.len() + 2 < elements.len())
    {
        return 0;
    }
    *init = IrExpr::ArrayInit { elem, elements };
    folded
}

/// Hoists pure, side-effect-free field initializers from `<init>` (when identical across all
/// constructors of a class) and `<clinit>` onto the class field declarations, removing the
/// redundant assignments from the method bodies.
///
/// `native_ctors` lists `(obf_class, ctor_desc)` pairs that will be emitted as native TypeScript
/// `constructor(...)` overloads. Leave cross-class static construction in `<clinit>` for the
/// emitter's dependency analysis: running a constructor can require further class definitions.
pub fn hoist_field_initializers(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    native_ctors: &HashSet<(String, String)>,
) -> HashMap<StaticFieldKey, IrExpr> {
    let mut hoisted: HashMap<StaticFieldKey, IrExpr> = HashMap::new();
    let quiet_ctors = find_quiet_constructors(classes, lifted_by_class);
    let static_free = find_static_free_constructors(classes, lifted_by_class, &quiet_ctors);

    for (cf, class_irs) in classes.iter().zip(lifted_by_class.iter_mut()) {
        // 1. Static fields from `<clinit>` block 0 leading pure prefix
        if let Some(clinit) = class_irs.iter_mut().find(|m| m.method_name == "<clinit>")
            && let Some(b0) = clinit.blocks.first_mut()
        {
            let mut seen_fields: HashSet<StaticFieldKey> = HashSet::new();
            let mut remove_indices: HashSet<usize> = HashSet::new();
            for (idx, st) in b0.stmts.iter().enumerate() {
                match st {
                    IrStmt::PutStatic { field, value }
                        if field.owner == cf.this_class && expr_is_hoistable_field_init(value) =>
                    {
                        let key = (
                            field.owner.clone(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        );
                        if seen_fields.insert(key.clone()) {
                            hoisted.insert(key, value.clone());
                            remove_indices.insert(idx);
                        }
                    }
                    _ => break,
                }
            }
            if !remove_indices.is_empty() {
                let mut i = 0;
                b0.stmts.retain(|_| {
                    let keep = !remove_indices.contains(&i);
                    i += 1;
                    keep
                });
            }
            hoist_unobserved_static_inits(
                cf,
                clinit,
                &mut hoisted,
                native_ctors,
                &quiet_ctors,
                &static_free,
            );
        }

        if cf.this_class == "sign/signlink" {
            continue;
        }

        // 2. Instance fields: collect leading pure `this.f = pure_init` prefix across ALL `<init>`s
        let init_indices: Vec<usize> = class_irs
            .iter()
            .enumerate()
            .filter(|(_, m)| m.method_name == "<init>")
            .map(|(i, _)| i)
            .collect();
        if init_indices.is_empty() {
            continue;
        }

        let mut per_init_maps: Vec<HashMap<StaticFieldKey, (usize, IrExpr)>> = Vec::new();
        for &mi in &init_indices {
            let mut map = HashMap::new();
            let mut seen: HashSet<StaticFieldKey> = HashSet::new();
            if let Some(b0) = class_irs[mi].blocks.first() {
                for (stmt_idx, st) in b0.stmts.iter().enumerate() {
                    // Allow leading `super.<init>()` before field initializers
                    if let IrStmt::Expr(IrExpr::Invoke {
                        kind: InvokeKind::Special,
                        method,
                        receiver: Some(recv),
                        ..
                    }) = st
                        && method.name == "<init>"
                        && matches!(recv.as_ref(), IrExpr::This(_))
                        && method.owner != cf.this_class
                    {
                        continue;
                    }
                    if let IrStmt::PutField {
                        receiver,
                        field,
                        value,
                    } = st
                        && matches!(receiver, IrExpr::This(_))
                        && field.owner == cf.this_class
                        && expr_is_hoistable_field_init(value)
                    {
                        let key = (
                            field.owner.clone(),
                            field.name.clone(),
                            field.descriptor.clone(),
                        );
                        if seen.insert(key.clone()) {
                            map.insert(key, (stmt_idx, value.clone()));
                        }
                        continue;
                    }
                    break;
                }
            }
            per_init_maps.push(map);
        }

        // Keep only fields initialized with the exact same pure expression in EVERY `<init>` of `cf`
        let common_keys: Vec<(StaticFieldKey, IrExpr)> = per_init_maps[0]
            .iter()
            .filter(|(k, (_, expr))| {
                per_init_maps[1..]
                    .iter()
                    .all(|m| m.get(*k).is_some_and(|(_, e2)| e2 == expr))
            })
            .map(|(k, (_, expr))| (k.clone(), expr.clone()))
            .collect();

        if !common_keys.is_empty() {
            for (k, expr) in &common_keys {
                hoisted.insert(k.clone(), expr.clone());
            }
            for (pos, &mi) in init_indices.iter().enumerate() {
                let to_remove: HashSet<usize> = common_keys
                    .iter()
                    .filter_map(|(k, _)| per_init_maps[pos].get(k).map(|(idx, _)| *idx))
                    .collect();
                if let Some(b0) = class_irs[mi].blocks.first_mut() {
                    let mut i = 0;
                    b0.stmts.retain(|_| {
                        let keep = !to_remove.contains(&i);
                        i += 1;
                        keep
                    });
                }
            }
        }
    }

    hoisted
}

/// [`hoist_unobserved_static_inits`] over every class, for after statics have moved between
/// classes (a store into another class's static, before, is one into the class's own now).
pub fn hoist_late_static_initializers(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    hoisted: &mut HashMap<StaticFieldKey, IrExpr>,
    native_ctors: &HashSet<(String, String)>,
) {
    let quiet_ctors = find_quiet_constructors(classes, lifted_by_class);
    let static_free = find_static_free_constructors(classes, lifted_by_class, &quiet_ctors);
    for (cf, class_irs) in classes.iter().zip(lifted_by_class.iter_mut()) {
        if let Some(clinit) = class_irs.iter_mut().find(|m| m.method_name == "<clinit>") {
            hoist_unobserved_static_inits(
                cf,
                clinit,
                hoisted,
                native_ctors,
                &quiet_ctors,
                &static_free,
            );
        }
    }
}

/// Static initializers further into `<clinit>` than its leading run of them (after a loop, say)
/// that nothing before them can see: the field is a static of the class, given its value once on
/// every way through `<clinit>`, from a value that reads nothing, and no code that runs before
/// that touches the field or could run code that does. Such a field takes the value at its
/// declaration, as a person would write it.
fn hoist_unobserved_static_inits(
    cf: &ClassFile,
    clinit: &mut IrMethod,
    hoisted: &mut HashMap<StaticFieldKey, IrExpr>,
    native_ctors: &HashSet<(String, String)>,
    quiet_ctors: &HashSet<(String, String)>,
    static_free: &HashSet<(String, String)>,
) {
    let owner = cf.this_class.as_str();
    // an instance of the class itself can be made in a static's initializer when making it
    // reads and writes none of the class's statics (which may not have their values yet)
    let own_statics_untouched = |e: &IrExpr| {
        let mut ok = true;
        crate::temps::visit_exprs_pub(e, &mut |x| {
            if let IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } = x
                && field.owner == owner
            {
                ok = false;
            }
        });
        ok
    };
    let instance_inits_quiet = cf
        .fields
        .iter()
        .filter(|f| !f.access_flags.is_static())
        .filter_map(|f| hoisted.get(&(owner.to_string(), f.name.clone(), f.descriptor.clone())))
        .all(own_statics_untouched);
    let blocks = &clinit.blocks;
    let n = blocks.len();
    let index: HashMap<u32, usize> = blocks.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
    let succ: Vec<Vec<usize>> = blocks
        .iter()
        .map(|b| {
            b.terminator
                .successors()
                .into_iter()
                .chain(b.exception_edges.iter().map(|e| e.handler_block))
                .filter_map(|id| index.get(&id).copied())
                .collect()
        })
        .collect();
    // the blocks reachable from `from` without passing through `avoid`
    let reach = |from: &[usize], avoid: Option<usize>| -> Vec<bool> {
        let mut seen = vec![false; n];
        let mut stack: Vec<usize> = from.iter().copied().filter(|&i| Some(i) != avoid).collect();
        while let Some(i) = stack.pop() {
            if std::mem::replace(&mut seen[i], true) {
                continue;
            }
            stack.extend(
                succ[i]
                    .iter()
                    .copied()
                    .filter(|&j| Some(j) != avoid && !seen[j]),
            );
        }
        seen
    };
    // the class's statics, by where they are declared
    let declared: HashMap<(&str, &str), usize> = cf
        .fields
        .iter()
        .enumerate()
        .filter(|(_, f)| f.access_flags.is_static())
        .map(|(i, f)| ((f.name.as_str(), f.descriptor.as_str()), i))
        .collect();
    let mut stores: HashMap<(String, String), usize> = HashMap::new();
    for b in blocks {
        for s in &b.stmts {
            if let IrStmt::PutStatic { field, .. } = s {
                *stores
                    .entry((field.name.clone(), field.descriptor.clone()))
                    .or_default() += 1;
            }
            for e in crate::temps::stmt_exprs(s) {
                crate::temps::visit_exprs_pub(e, &mut |x| {
                    if let IrExpr::PostIncStatic { field, .. } = x {
                        *stores
                            .entry((field.name.clone(), field.descriptor.clone()))
                            .or_default() += 2;
                    }
                });
            }
        }
    }

    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut constructs_owner = false;
    // fields given their value at the declaration by this pass
    let mut taken_fields: HashSet<(String, String)> = HashSet::new();
    for b in 0..n {
        let after = reach(&succ[b], None);
        // run at most once, and on every way to a normal return
        if after[b] {
            continue;
        }
        if b != 0 {
            let without = reach(&[0], Some(b));
            if (0..n).any(|i| without[i] && matches!(blocks[i].terminator, IrTerminator::Return(_)))
            {
                continue;
            }
        }
        let mut seen = SeenBefore::new(owner, quiet_ctors);
        // (an initializer taken from another block runs first now: it only sets its own field)
        for (i, blk) in blocks.iter().enumerate() {
            if i != b && !after[i] {
                for s in &blk.stmts {
                    seen.stmt(s);
                }
                seen.terminator(&blk.terminator);
            }
        }
        for (si, s) in blocks[b].stmts.iter().enumerate() {
            if let IrStmt::PutStatic { field, value } = s
                && field.owner == owner
                && let Some(&at) = declared.get(&(field.name.as_str(), field.descriptor.as_str()))
                && stores.get(&(field.name.clone(), field.descriptor.clone())) == Some(&1)
                && !seen.noisy
                && !seen
                    .touched
                    .contains(&(field.name.clone(), field.descriptor.clone()))
                && !hoisted.contains_key(&(
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                ))
            {
                // a static it reads already has its value at a declaration before this one,
                // and nothing in `<clinit>` changes it
                let readable = |g: &lazarus_classfile::MemberRef| -> bool {
                    let nd = (g.name.clone(), g.descriptor.clone());
                    g.owner == owner
                        && declared
                            .get(&(g.name.as_str(), g.descriptor.as_str()))
                            .is_some_and(|&i| i < at)
                        && hoisted.contains_key(&(
                            g.owner.clone(),
                            g.name.clone(),
                            g.descriptor.clone(),
                        ))
                        && (taken_fields.contains(&nd) || !stores.contains_key(&nd))
                };
                let size = |e: &IrExpr| match e {
                    IrExpr::IntConst(n) => *n >= 0,
                    IrExpr::GetStatic { field, .. } => readable(field),
                    _ => false,
                };
                fn hoistable_own_expr(
                    e: &IrExpr,
                    allow_bool_static: bool,
                    readable: &dyn Fn(&lazarus_classfile::MemberRef) -> bool,
                ) -> bool {
                    match e {
                        IrExpr::Null
                        | IrExpr::IntConst(_)
                        | IrExpr::LongConst(_)
                        | IrExpr::FloatConst(_)
                        | IrExpr::DoubleConst(_)
                        | IrExpr::StringConst(_) => true,
                        IrExpr::GetStatic { field, .. } => {
                            (allow_bool_static || field.descriptor != "Z") && readable(field)
                        }
                        IrExpr::NewArray { length, .. } => match length.as_ref() {
                            IrExpr::IntConst(n) => *n >= 0,
                            IrExpr::GetStatic { field, .. } => readable(field),
                            _ => false,
                        },
                        IrExpr::MultiANewArray { dims, .. } => dims.iter().all(|d| match d {
                            IrExpr::IntConst(n) => *n >= 0,
                            IrExpr::GetStatic { field, .. } => readable(field),
                            _ => false,
                        }),
                        IrExpr::ArrayInit { elem, elements } => {
                            let elem_allow_bool =
                                !matches!(elem, crate::types::ArrayElemType::Boolean);
                            elements
                                .iter()
                                .all(|el| hoistable_own_expr(el, elem_allow_bool, readable))
                        }
                        _ => false,
                    }
                }
                let ok = match value {
                    IrExpr::GetStatic { field, .. } => readable(field),
                    IrExpr::NewArray { length, .. } => size(length),
                    IrExpr::MultiANewArray { dims, .. } => dims.iter().all(size),
                    IrExpr::ArrayInit { elem, elements } => {
                        let elem_allow_bool = !matches!(elem, crate::types::ArrayElemType::Boolean);
                        elements
                            .iter()
                            .all(|el| hoistable_own_expr(el, elem_allow_bool, &readable))
                    }
                    IrExpr::NewObject {
                        class,
                        ctor_desc,
                        args,
                    } if class == owner => {
                        let key = (class.clone(), ctor_desc.clone());
                        native_ctors.contains(&key)
                            && static_free.contains(&key)
                            && instance_inits_quiet
                            && args.iter().all(|a| hoistable_own_expr(a, true, &readable))
                    }
                    _ => {
                        expr_is_hoistable_field_init(value)
                            && constructs_quietly(value, quiet_ctors)
                    }
                };
                if ok {
                    constructs_owner |=
                        matches!(value, IrExpr::NewObject { class, .. } if class == owner);
                    let key = (
                        field.owner.clone(),
                        field.name.clone(),
                        field.descriptor.clone(),
                    );
                    hoisted.insert(key, value.clone());
                    taken_fields.insert((field.name.clone(), field.descriptor.clone()));
                    taken.push((b, si));
                    continue;
                }
            }
            seen.stmt(s);
        }
    }
    // A generated constructor runs its class initializer on first use. If part of that initializer
    // stays lazy, constructing the class at module load would re-enter it before its fields exist.
    // Keep the dependent field reads with their original assignments in that case.
    if constructs_owner
        && !(n == 1
            && taken.len() == blocks[0].stmts.len()
            && matches!(blocks[0].terminator, IrTerminator::Return(None)))
    {
        for (name, desc) in taken_fields {
            hoisted.remove(&(owner.to_owned(), name, desc));
        }
        return;
    }
    taken.sort_unstable();
    for &(b, si) in taken.iter().rev() {
        clinit.blocks[b].stmts.remove(si);
    }
}

/// Whether every constructor of the program an initializer runs is quiet (see
/// [`find_quiet_constructors`]): one that is not could read statics `<clinit>` sets before it.
fn constructs_quietly(e: &IrExpr, quiet_ctors: &HashSet<(String, String)>) -> bool {
    let mut ok = true;
    crate::temps::visit_exprs_pub(e, &mut |x| match x {
        IrExpr::NewObject {
            class, ctor_desc, ..
        } => ok &= quiet_ctors.contains(&(class.clone(), ctor_desc.clone())),
        IrExpr::Alloc(_) => ok = false,
        _ => {}
    });
    ok
}

/// Constructors `(class, descriptor)` of the program that nothing can see run, so a static
/// initializer using one can run earlier: they call nothing but a quiet superclass constructor
/// (or `Object`'s), construct only with quiet constructors, touch no other class's statics, and
/// their class and its superclasses initialize nothing but constants (a linked list's `new
/// LinkList()`, which only links its sentinel node).
fn find_quiet_constructors(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
) -> HashSet<(String, String)> {
    let by_name: HashMap<&str, usize> = classes
        .iter()
        .enumerate()
        .map(|(i, c)| (c.this_class.as_str(), i))
        .collect();
    let plain_init = |class: &str| -> bool {
        let mut c = class.to_string();
        for _ in 0..64 {
            let Some(&i) = by_name.get(c.as_str()) else {
                return c == "java/lang/Object";
            };
            if let Some(m) = lifted_by_class[i]
                .iter()
                .find(|m| m.method_name == "<clinit>")
                && !only_sets_constants(m, &c)
            {
                return false;
            }
            match &classes[i].super_class {
                Some(s) => c = s.clone(),
                None => return true,
            }
        }
        false
    };
    let mut quiet: HashSet<(String, String)> = classes
        .iter()
        .zip(lifted_by_class)
        .filter(|(cf, _)| plain_init(&cf.this_class))
        .flat_map(|(cf, ms)| {
            ms.iter()
                .filter(|m| m.method_name == "<init>")
                .map(|m| (cf.this_class.clone(), m.descriptor.clone()))
        })
        .collect();
    // assume them all quiet and drop the ones that are not, until nothing changes
    loop {
        let before = quiet.clone();
        quiet.retain(|(class, desc)| {
            let Some(m) = lifted_by_class[by_name[class.as_str()]]
                .iter()
                .find(|m| m.method_name == "<init>" && &m.descriptor == desc)
            else {
                return false;
            };
            let mut seen = SeenBefore::new(class, &before);
            for b in &m.blocks {
                for s in &b.stmts {
                    seen.stmt(s);
                }
                seen.terminator(&b.terminator);
            }
            !seen.noisy
        });
        if quiet.len() == before.len() {
            return quiet;
        }
    }
}

/// Constructors a static initializer of their own class can run (`static INSTANCE = new C()`):
/// quiet as [`find_quiet_constructors`] has it, except that their class's own `<clinit>` may do
/// anything (it is the one running), as long as they read and write none of the class's
/// statics, nor call or construct with one of its constructors that does.
/// Constructors `(class, descriptor)` whose execution reads/writes no static fields of any class
/// (and whose superclasses initialize only constants). Safe to run inside a static field
/// declaration on the class itself.
pub fn find_static_free_ctors(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
) -> HashSet<(String, String)> {
    let quiet = find_quiet_constructors(classes, lifted_by_class);
    find_static_free_constructors(classes, lifted_by_class, &quiet)
}

/// Constructors that read and write no statics of their own class (or other classes).
fn find_static_free_constructors(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    quiet: &HashSet<(String, String)>,
) -> HashSet<(String, String)> {
    let by_name: HashMap<&str, usize> = classes
        .iter()
        .enumerate()
        .map(|(i, c)| (c.this_class.as_str(), i))
        .collect();
    // the superclasses initialize nothing but constants
    let plain_supers = |class: &str| -> bool {
        let mut c = match by_name.get(class) {
            Some(&i) => classes[i].super_class.clone(),
            None => return false,
        };
        for _ in 0..64 {
            let Some(name) = c else { return true };
            let Some(&i) = by_name.get(name.as_str()) else {
                return name == "java/lang/Object";
            };
            if let Some(m) = lifted_by_class[i]
                .iter()
                .find(|m| m.method_name == "<clinit>")
                && !only_sets_constants(m, &name)
            {
                return false;
            }
            c = classes[i].super_class.clone();
        }
        false
    };
    let mut free: HashSet<(String, String)> = classes
        .iter()
        .zip(lifted_by_class)
        .filter(|(cf, _)| !cf.access_flags.is_interface() && plain_supers(&cf.this_class))
        .flat_map(|(cf, ms)| {
            ms.iter()
                .filter(|m| m.method_name == "<init>")
                .map(|m| (cf.this_class.clone(), m.descriptor.clone()))
        })
        .collect();
    loop {
        let before = free.clone();
        free.retain(|(class, desc)| {
            let Some(m) = lifted_by_class[by_name[class.as_str()]]
                .iter()
                .find(|m| m.method_name == "<init>" && &m.descriptor == desc)
            else {
                return false;
            };
            // Only `class`'s own constructors may skip the `quiet` `<clinit>` check (because
            // `class`'s `<clinit>` is the one running). Any OTHER class constructed here must be
            // genuinely quiet so constructing it cannot trigger another class's `<clinit>`.
            let mut seen = SeenBefore::with_own_ctors(class, quiet, &before);
            let mut own = false;
            let mut own_ctor_ok = true;
            for b in &m.blocks {
                for st in &b.stmts {
                    seen.stmt(st);
                    own |= matches!(st, IrStmt::PutStatic { field, .. } if field.owner == *class);
                    for e in crate::temps::stmt_exprs(st) {
                        crate::temps::visit_exprs_pub(e, &mut |x| match x {
                            IrExpr::GetStatic { field, .. }
                            | IrExpr::PostIncStatic { field, .. }
                                if field.owner == *class =>
                            {
                                own = true
                            }
                            IrExpr::NewObject {
                                class: c,
                                ctor_desc,
                                ..
                            } if c == class => {
                                own_ctor_ok &= before.contains(&(c.clone(), ctor_desc.clone()))
                            }
                            IrExpr::Invoke {
                                kind: InvokeKind::Special,
                                method,
                                ..
                            } if method.name == "<init>" && method.owner == *class => {
                                own_ctor_ok &= before
                                    .contains(&(method.owner.clone(), method.descriptor.clone()))
                            }
                            _ => {}
                        });
                    }
                }
                seen.terminator(&b.terminator);
            }
            !seen.noisy && !own && own_ctor_ok
        });
        if free.len() == before.len() {
            return free;
        }
    }
}

/// Whether a `<clinit>` of `class` does nothing but give its statics constant values.
fn only_sets_constants(clinit: &IrMethod, class: &str) -> bool {
    fn constant(e: &IrExpr) -> bool {
        match e {
            IrExpr::Null
            | IrExpr::IntConst(_)
            | IrExpr::LongConst(_)
            | IrExpr::FloatConst(_)
            | IrExpr::DoubleConst(_)
            | IrExpr::StringConst(_) => true,
            IrExpr::NewArray { length, .. } => matches!(**length, IrExpr::IntConst(n) if n >= 0),
            IrExpr::MultiANewArray { dims, .. } => dims
                .iter()
                .all(|d| matches!(d, IrExpr::IntConst(n) if *n >= 0)),
            IrExpr::ArrayInit { elements, .. } => elements.iter().all(constant),
            _ => false,
        }
    }
    clinit.blocks.iter().all(|b| {
        matches!(b.terminator, IrTerminator::Return(None) | IrTerminator::Goto(_))
            && b.stmts.iter().all(|s| {
                matches!(s, IrStmt::PutStatic { field, value } if field.owner == class && constant(value))
            })
    })
}

/// What a piece of code did, for [`hoist_unobserved_static_inits`] (the part of `<clinit>` run
/// before an initializer) and [`find_quiet_constructors`] (a constructor's body).
struct SeenBefore<'a> {
    owner: &'a str,
    quiet_ctors: &'a HashSet<(String, String)>,
    own_ctors: Option<&'a HashSet<(String, String)>>,
    /// statics `(name, descriptor)` read or written
    touched: HashSet<(String, String)>,
    /// something could have run other code (a call, a constructor, another class's initializer)
    noisy: bool,
}

impl<'a> SeenBefore<'a> {
    fn new(owner: &'a str, quiet_ctors: &'a HashSet<(String, String)>) -> Self {
        SeenBefore {
            owner,
            quiet_ctors,
            own_ctors: None,
            touched: HashSet::new(),
            noisy: false,
        }
    }

    fn with_own_ctors(
        owner: &'a str,
        quiet_ctors: &'a HashSet<(String, String)>,
        own_ctors: &'a HashSet<(String, String)>,
    ) -> Self {
        SeenBefore {
            owner,
            quiet_ctors,
            own_ctors: Some(own_ctors),
            touched: HashSet::new(),
            noisy: false,
        }
    }

    fn quiet_ctor(&self, class: &str, desc: &str) -> bool {
        let key = (class.to_string(), desc.to_string());
        self.quiet_ctors.contains(&key)
            || (class == self.owner && self.own_ctors.is_some_and(|s| s.contains(&key)))
    }

    fn static_ref(&mut self, field: &lazarus_classfile::MemberRef) {
        self.touched
            .insert((field.name.clone(), field.descriptor.clone()));
        // touching another class's static may run its initializer
        if field.owner != self.owner && !field.owner.starts_with("java/") {
            self.noisy = true;
        }
    }

    fn expr(&mut self, e: &IrExpr) {
        crate::temps::visit_exprs_pub(e, &mut |x| match x {
            IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } => {
                self.static_ref(field)
            }
            IrExpr::Invoke { kind, method, .. } => {
                let quiet = match kind {
                    InvokeKind::Static => {
                        matches!(
                            method.owner.as_str(),
                            "java/lang/Math" | "java/lang/StrictMath"
                        )
                    }
                    // a constructor's call of its superclass's
                    InvokeKind::Special => {
                        method.name == "<init>"
                            && (method.owner == "java/lang/Object"
                                || self.quiet_ctor(&method.owner, &method.descriptor))
                    }
                    InvokeKind::Virtual => {
                        method.owner == "java/lang/String"
                            && matches!(
                                method.name.as_str(),
                                "substring"
                                    | "toLowerCase"
                                    | "toUpperCase"
                                    | "length"
                                    | "charAt"
                                    | "trim"
                                    | "equals"
                                    | "hashCode"
                                    | "indexOf"
                                    | "startsWith"
                                    | "endsWith"
                                    | "isEmpty"
                            )
                    }
                    _ => false,
                };
                if !quiet {
                    self.noisy = true;
                }
            }
            IrExpr::NewExternal { class, .. } => {
                if !class.starts_with("java/") {
                    self.noisy = true;
                }
            }
            IrExpr::NewObject {
                class, ctor_desc, ..
            } => {
                if !self.quiet_ctor(class, ctor_desc) {
                    self.noisy = true;
                }
            }
            // `toString()` of anything
            IrExpr::Alloc(_) | IrExpr::StringConcat(_) => self.noisy = true,
            _ => {}
        });
    }

    fn stmt(&mut self, s: &IrStmt) {
        if let IrStmt::PutStatic { field, .. } = s {
            self.static_ref(field);
        }
        for e in crate::temps::stmt_exprs(s) {
            self.expr(e);
        }
    }

    fn terminator(&mut self, t: &IrTerminator) {
        match t {
            IrTerminator::CondBranch { cond, .. } => {
                crate::temps::visit_cond_exprs(cond, &mut |x| self.expr(x));
            }
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => self.expr(expr),
            _ => {}
        }
    }
}

/// Returns true iff `e` is a self-contained pure constant or primitive/reference allocation that
/// can be safely hoisted onto a TypeScript class field declaration with zero circular-import TDZ
/// risk.
fn expr_is_hoistable_field_init(e: &IrExpr) -> bool {
    match e {
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_) => true,
        IrExpr::NewArray { length, .. } => {
            matches!(length.as_ref(), IrExpr::IntConst(n) if *n >= 0)
        }
        IrExpr::MultiANewArray { dims, .. } => dims
            .iter()
            .all(|d| matches!(d, IrExpr::IntConst(n) if *n >= 0)),
        IrExpr::ArrayInit { elements, .. } => elements.iter().all(|el| {
            expr_is_hoistable_field_init(el) && !matches!(el, IrExpr::NewExternal { .. })
        }),
        IrExpr::NewExternal { class, args, .. } => {
            matches!(
                class.as_str(),
                "java/util/Random"
                    | "java/util/Hashtable"
                    | "java/awt/Color"
                    | "java/awt/Font"
                    | "java/math/BigInteger"
            ) && args.iter().all(|a| {
                matches!(
                    a,
                    IrExpr::IntConst(_)
                        | IrExpr::LongConst(_)
                        | IrExpr::FloatConst(_)
                        | IrExpr::DoubleConst(_)
                        | IrExpr::StringConst(_)
                )
            })
        }
        _ => false,
    }
}

/// Whole-program fixed-point inference of non-null parameters, non-null return types, and
/// non-null fields (with hoisted pure initializers) for closed internal methods & fields.
pub fn find_non_null_signatures(
    classes: &[ClassFile],
    methods: &[IrMethod],
    hierarchy: &ClassHierarchy,
    hoisted_field_inits: HashMap<StaticFieldKey, IrExpr>,
    single_native_ctors: &HashSet<String>,
) -> NonNullSigs {
    // Without an emitter's control-flow proof, use the constructor entry prefix.
    let mut declared_instance_ref_fields: HashMap<String, HashSet<StaticFieldKey>> = HashMap::new();
    for cf in classes {
        for f in &cf.fields {
            if f.access_flags.is_static() {
                continue;
            }
            let is_ref = f.descriptor.starts_with('[')
                || (f.descriptor.starts_with('L') && f.descriptor != "Ljava/lang/Object;");
            if !is_ref {
                continue;
            }
            let fkey = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
            if !hoisted_field_inits.contains_key(&fkey) {
                declared_instance_ref_fields
                    .entry(cf.this_class.clone())
                    .or_default()
                    .insert(fkey);
            }
        }
    }

    let mut assigned = HashSet::new();
    for m in methods {
        if m.method_name != "<init>"
            || !single_native_ctors.contains(&m.class_name)
            || m.blocks.is_empty()
        {
            continue;
        }
        let Some(class_fields) = declared_instance_ref_fields.get(&m.class_name) else {
            continue;
        };
        let entry = &m.blocks[0];
        if !entry.exception_edges.is_empty() {
            continue;
        }
        let entry_has_pred = m.blocks.iter().any(|b| {
            b.terminator.successors().contains(&entry.id)
                || b.exception_edges
                    .iter()
                    .any(|e| e.handler_block == entry.id)
        });
        if entry_has_pred {
            continue;
        }

        let mut seen_this_call = false;
        let mut read_before_write = HashSet::new();
        for s in &entry.stmts {
            collect_all_field_reads_stmt(s, class_fields, hierarchy, &mut read_before_write);
            if let IrStmt::PutField {
                receiver: IrExpr::This(_),
                field,
                ..
            } = s
                && field.owner == m.class_name
                && !seen_this_call
            {
                let fkey = (
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                );
                if class_fields.contains(&fkey) && !read_before_write.contains(&fkey) {
                    assigned.insert(fkey);
                }
            }
            if stmt_calls_method_on_this(s) {
                seen_this_call = true;
            }
        }
    }

    find_non_null_signatures_with_ctor_fields(
        classes,
        methods,
        hierarchy,
        hoisted_field_inits,
        &assigned,
    )
}

/// Infers reference nullability when the caller has already identified the instance fields
/// assigned before their JVM default can be observed. Every write still participates in inference.
pub fn find_non_null_signatures_with_ctor_fields<'a>(
    classes: &[ClassFile],
    methods: &[IrMethod],
    hierarchy: &ClassHierarchy,
    hoisted_field_inits: HashMap<StaticFieldKey, IrExpr>,
    ctor_assigned: impl IntoIterator<Item = &'a StaticFieldKey>,
) -> NonNullSigs {
    let closed_methods = find_closed_internal_methods(classes, hierarchy);

    // Track which closed methods actually have >= 1 call site in the JAR
    let mut called_methods: HashSet<MethodKey> = HashSet::new();
    let mut field_write_counts: HashMap<StaticFieldKey, usize> = HashMap::new();
    let mut null_checked_fields: HashSet<StaticFieldKey> = HashSet::new();
    let mut array_field_has_non_null_store: HashSet<StaticFieldKey> = HashSet::new();
    let mut array_field_has_null_store: HashSet<StaticFieldKey> = HashSet::new();
    for m in methods {
        for b in &m.blocks {
            for s in &b.stmts {
                collect_called_methods_stmt(s, &mut called_methods);
                collect_field_null_facts_stmt(
                    s,
                    hierarchy,
                    &mut field_write_counts,
                    &mut null_checked_fields,
                    &mut array_field_has_non_null_store,
                    &mut array_field_has_null_store,
                );
            }
            collect_called_methods_term(&b.terminator, &mut called_methods);
            collect_field_null_facts_term(&b.terminator, &mut null_checked_fields);
        }
    }
    for init_expr in hoisted_field_inits.values() {
        collect_called_methods_expr(init_expr, &mut called_methods);
    }

    // Start optimistically: all closed ref/array params (except Object) on called methods
    let mut non_null_params: HashMap<MethodKey, BTreeSet<usize>> = HashMap::new();
    for m in methods {
        let key = (
            m.class_name.clone(),
            m.method_name.clone(),
            m.descriptor.clone(),
        );
        if !closed_methods.contains(&key) || !called_methods.contains(&key) {
            continue;
        }
        let mut set = BTreeSet::new();
        for (idx, p) in m.params.iter().enumerate() {
            let is_nullable_ref = match &p.ir_type {
                crate::types::IrType::Ref(c) => c != "java/lang/Object",
                crate::types::IrType::Array(_) => true,
                _ => false,
            };
            if is_nullable_ref {
                set.insert(idx);
            }
        }
        if !set.is_empty() {
            non_null_params.insert(key, set);
        }
    }

    // Start optimistically with hoisted ref/array fields whose hoisted initializer is non-null
    let mut non_null_fields: HashSet<StaticFieldKey> = hoisted_field_inits
        .iter()
        .filter(|((_, _, desc), init_expr)| {
            (desc.starts_with('[') || (desc.starts_with('L') && desc != "Ljava/lang/Object;"))
                && matches!(
                    init_expr,
                    IrExpr::NewArray { .. }
                        | IrExpr::MultiANewArray { .. }
                        | IrExpr::ArrayInit { .. }
                        | IrExpr::StringConst(_)
                        | IrExpr::NewExternal { .. }
                        | IrExpr::NewObject { .. }
                )
        })
        .map(|(k, _)| k.clone())
        .collect();

    non_null_fields.extend(
        ctor_assigned
            .into_iter()
            .filter(|key| {
                let desc = key.2.as_str();
                (desc.starts_with('[') || (desc.starts_with('L') && desc != "Ljava/lang/Object;"))
                    && !hoisted_field_inits.contains_key(*key)
            })
            .cloned(),
    );

    // A write-once constructor field can also take a value from a dense lookup array.
    let mut dense_array_ctor_fields = HashSet::new();
    for entry in methods
        .iter()
        .filter(|m| m.method_name == "<init>")
        .filter_map(|m| m.blocks.first())
    {
        for stmt in &entry.stmts {
            if let IrStmt::PutField {
                receiver: IrExpr::This(_),
                field,
                value: IrExpr::ArrayLoad { array, .. },
            } = stmt
            {
                let fkey = discarded_reads::field_key(hierarchy, field);
                if non_null_fields.contains(&fkey)
                    && !hoisted_field_inits.contains_key(&fkey)
                    && field_write_counts.get(&fkey) == Some(&1)
                    && !null_checked_fields.contains(&fkey)
                    && let Some(arr_key) = array_field_key(array)
                    && array_field_has_non_null_store.contains(&arr_key)
                    && !array_field_has_null_store.contains(&arr_key)
                {
                    dense_array_ctor_fields.insert(fkey);
                }
            }
        }
    }

    // Precompute readonly params per method
    let readonly_per_method: Vec<BTreeMap<LocalVar, usize>> =
        methods.iter().map(find_readonly_params).collect();

    // Also find locals in each method that are assigned ONLY once (single-def) with a non-null expr
    let mut non_null_returns: HashSet<MethodKey> = HashSet::new();

    for _ in 0..8 {
        let mut changed = false;

        // 0. Prune any field in `non_null_fields` that has ANY remaining PutField/PutStatic writing
        //    a potentially-null value
        let mut bad_fields: Vec<StaticFieldKey> = Vec::new();
        for (mi, m) in methods.iter().enumerate() {
            let nn_param_vars = method_nn_param_vars(m, &readonly_per_method[mi], &non_null_params);
            let entry_nn_locals =
                find_single_def_nn_locals(m, &nn_param_vars, &non_null_returns, &non_null_fields);
            for b in &m.blocks {
                let mut blk_locals = nn_param_vars.clone();
                blk_locals.extend(entry_nn_locals.iter().copied());
                let mut blk_temps = HashSet::new();
                for s in &b.stmts {
                    match s {
                        IrStmt::PutField { field, value, .. }
                        | IrStmt::PutStatic { field, value } => {
                            let fkey = discarded_reads::field_key(hierarchy, field);
                            if non_null_fields.contains(&fkey)
                                && !dense_array_ctor_fields.contains(&fkey)
                                && !expr_is_definitely_non_null(
                                    value,
                                    &blk_locals,
                                    &blk_temps,
                                    &non_null_returns,
                                    &non_null_fields,
                                )
                            {
                                bad_fields.push(fkey);
                            }
                        }
                        _ => {}
                    }
                    update_nn_stmt(
                        s,
                        &mut blk_locals,
                        &mut blk_temps,
                        &non_null_returns,
                        &non_null_fields,
                    );
                }
            }
        }
        for fk in bad_fields {
            if non_null_fields.remove(&fk) {
                changed = true;
            }
        }

        // 1. Recompute `non_null_returns` monotonically for closed methods
        let mut next_returns = HashSet::new();
        for (mi, m) in methods.iter().enumerate() {
            let key = (
                m.class_name.clone(),
                m.method_name.clone(),
                m.descriptor.clone(),
            );
            if !closed_methods.contains(&key) {
                continue;
            }
            let ret_is_ref = match &m.return_type {
                lazarus_classfile::ReturnType::Type(lazarus_classfile::FieldType::Object(c)) => {
                    c != "java/lang/Object"
                }
                lazarus_classfile::ReturnType::Type(lazarus_classfile::FieldType::Array(_)) => true,
                _ => false,
            };
            if !ret_is_ref {
                continue;
            }
            let nn_param_vars = method_nn_param_vars(m, &readonly_per_method[mi], &non_null_params);
            let entry_nn_locals =
                find_single_def_nn_locals(m, &nn_param_vars, &non_null_returns, &non_null_fields);
            let mut saw_ret = false;
            let mut all_nn = true;
            for b in &m.blocks {
                let mut blk_locals = nn_param_vars.clone();
                blk_locals.extend(entry_nn_locals.iter().copied());
                let mut blk_temps = HashSet::new();
                for s in &b.stmts {
                    update_nn_stmt(
                        s,
                        &mut blk_locals,
                        &mut blk_temps,
                        &non_null_returns,
                        &non_null_fields,
                    );
                }
                if let IrTerminator::Return(Some(e)) = &b.terminator {
                    saw_ret = true;
                    if !expr_is_definitely_non_null(
                        e,
                        &blk_locals,
                        &blk_temps,
                        &non_null_returns,
                        &non_null_fields,
                    ) {
                        all_nn = false;
                        break;
                    }
                }
            }
            if saw_ret && all_nn {
                next_returns.insert(key);
            }
        }
        if next_returns != non_null_returns {
            non_null_returns = next_returns;
            changed = true;
        }

        // 2. Prune any `(callee, idx)` where ANY call site passes a potentially-null argument
        let mut to_remove: Vec<(MethodKey, usize)> = Vec::new();
        for (mi, m) in methods.iter().enumerate() {
            let nn_param_vars = method_nn_param_vars(m, &readonly_per_method[mi], &non_null_params);
            let entry_nn_locals =
                find_single_def_nn_locals(m, &nn_param_vars, &non_null_returns, &non_null_fields);

            for b in &m.blocks {
                let mut blk_locals = nn_param_vars.clone();
                blk_locals.extend(entry_nn_locals.iter().copied());
                let mut blk_temps = HashSet::new();
                for s in &b.stmts {
                    check_call_args_nn_stmt(
                        s,
                        &blk_locals,
                        &blk_temps,
                        &non_null_params,
                        &non_null_returns,
                        &non_null_fields,
                        hierarchy,
                        &mut to_remove,
                    );
                    update_nn_stmt(
                        s,
                        &mut blk_locals,
                        &mut blk_temps,
                        &non_null_returns,
                        &non_null_fields,
                    );
                }
                check_call_args_nn_term(
                    &b.terminator,
                    &blk_locals,
                    &blk_temps,
                    &non_null_params,
                    &non_null_returns,
                    &non_null_fields,
                    hierarchy,
                    &mut to_remove,
                );
            }
        }
        let empty_locals = HashSet::new();
        let empty_temps = HashSet::new();
        for init_expr in hoisted_field_inits.values() {
            check_call_args_nn_expr(
                init_expr,
                &empty_locals,
                &empty_temps,
                &non_null_params,
                &non_null_returns,
                &non_null_fields,
                hierarchy,
                &mut to_remove,
            );
        }

        for (k, idx) in to_remove {
            if let Some(set) = non_null_params.get_mut(&k)
                && set.remove(&idx)
            {
                changed = true;
            }
        }
        non_null_params.retain(|_, set| !set.is_empty());

        if !changed {
            break;
        }
    }

    NonNullSigs {
        non_null_params,
        non_null_returns,
        non_null_fields,
        hoisted_field_inits,
    }
}

fn array_field_key(e: &IrExpr) -> Option<StaticFieldKey> {
    match e {
        IrExpr::GetStatic { field, .. } | IrExpr::GetField { field, .. } => Some((
            field.owner.clone(),
            field.name.clone(),
            field.descriptor.clone(),
        )),
        _ => None,
    }
}

fn stmt_calls_method_on_this(s: &IrStmt) -> bool {
    fn expr_calls_this(e: &IrExpr) -> bool {
        match e {
            IrExpr::Invoke {
                method,
                receiver: Some(r),
                args,
                ..
            } => {
                (matches!(r.as_ref(), IrExpr::This(_)) && method.name != "<init>")
                    || expr_calls_this(r)
                    || args.iter().any(expr_calls_this)
            }
            IrExpr::Invoke { args, .. }
            | IrExpr::NewExternal { args, .. }
            | IrExpr::NewObject { args, .. }
            | IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::StringConcat(args) => args.iter().any(expr_calls_this),
            IrExpr::BinOp { lhs, rhs, .. }
            | IrExpr::ArrayLoad {
                array: lhs,
                index: rhs,
                ..
            } => expr_calls_this(lhs) || expr_calls_this(rhs),
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::GetField {
                receiver: operand, ..
            }
            | IrExpr::PostIncField {
                receiver: operand, ..
            }
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. } => expr_calls_this(operand),
            IrExpr::Ternary {
                then_expr,
                else_expr,
                ..
            } => expr_calls_this(then_expr) || expr_calls_this(else_expr),
            _ => false,
        }
    }
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => expr_calls_this(value),
        IrStmt::PutField {
            receiver, value, ..
        } => expr_calls_this(receiver) || expr_calls_this(value),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => expr_calls_this(array) || expr_calls_this(index) || expr_calls_this(value),
    }
}

fn collect_field_null_facts_cond(cond: &IrCondition, null_checked: &mut HashSet<StaticFieldKey>) {
    match cond {
        IrCondition::IsNull { expr, .. } => {
            if let Some(k) = array_field_key(expr) {
                null_checked.insert(k);
            }
            collect_field_null_facts_expr(expr, null_checked);
        }
        IrCondition::RefCmp { lhs, rhs, .. } => {
            if matches!(lhs, IrExpr::Null)
                && let Some(k) = array_field_key(rhs)
            {
                null_checked.insert(k);
            }
            if matches!(rhs, IrExpr::Null)
                && let Some(k) = array_field_key(lhs)
            {
                null_checked.insert(k);
            }
            collect_field_null_facts_expr(lhs, null_checked);
            collect_field_null_facts_expr(rhs, null_checked);
        }
        IrCondition::IntCmp { lhs, rhs, .. } => {
            collect_field_null_facts_expr(lhs, null_checked);
            collect_field_null_facts_expr(rhs, null_checked);
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_field_null_facts_cond(a, null_checked);
            collect_field_null_facts_cond(b, null_checked);
        }
    }
}

fn collect_field_null_facts_expr(e: &IrExpr, null_checked: &mut HashSet<StaticFieldKey>) {
    match e {
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_field_null_facts_cond(cond, null_checked);
            collect_field_null_facts_expr(then_expr, null_checked);
            collect_field_null_facts_expr(else_expr, null_checked);
        }
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            collect_field_null_facts_expr(lhs, null_checked);
            collect_field_null_facts_expr(rhs, null_checked);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            collect_field_null_facts_expr(operand, null_checked);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_field_null_facts_expr(r, null_checked);
            }
            for a in args {
                collect_field_null_facts_expr(a, null_checked);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_field_null_facts_expr(a, null_checked);
            }
        }
        _ => {}
    }
}

fn collect_field_null_facts_stmt(
    s: &IrStmt,
    hierarchy: &ClassHierarchy,
    write_counts: &mut HashMap<StaticFieldKey, usize>,
    null_checked: &mut HashSet<StaticFieldKey>,
    arr_nn_stores: &mut HashSet<StaticFieldKey>,
    arr_null_stores: &mut HashSet<StaticFieldKey>,
) {
    match s {
        IrStmt::PutField {
            receiver,
            field,
            value,
        } => {
            *write_counts
                .entry(discarded_reads::field_key(hierarchy, field))
                .or_default() += 1;
            collect_field_null_facts_expr(receiver, null_checked);
            collect_field_null_facts_expr(value, null_checked);
        }
        IrStmt::PutStatic { field, value } => {
            *write_counts
                .entry(discarded_reads::field_key(hierarchy, field))
                .or_default() += 1;
            collect_field_null_facts_expr(value, null_checked);
        }
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            if let Some(ak) = array_field_key(array) {
                if matches!(value, IrExpr::Null) {
                    arr_null_stores.insert(ak);
                } else {
                    arr_nn_stores.insert(ak);
                }
            }
            collect_field_null_facts_expr(array, null_checked);
            collect_field_null_facts_expr(index, null_checked);
            collect_field_null_facts_expr(value, null_checked);
        }
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_field_null_facts_expr(value, null_checked),
    }
}

fn collect_field_null_facts_term(t: &IrTerminator, null_checked: &mut HashSet<StaticFieldKey>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_field_null_facts_cond(cond, null_checked),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_field_null_facts_expr(expr, null_checked),
        _ => {}
    }
}

fn method_nn_param_vars(
    m: &IrMethod,
    readonly: &BTreeMap<LocalVar, usize>,
    non_null_params: &HashMap<MethodKey, BTreeSet<usize>>,
) -> HashSet<LocalVar> {
    let key = (
        m.class_name.clone(),
        m.method_name.clone(),
        m.descriptor.clone(),
    );
    let mut out = HashSet::new();
    if let Some(indices) = non_null_params.get(&key) {
        for (&lv, &idx) in readonly {
            if indices.contains(&idx) {
                out.insert(lv);
            }
        }
    }
    out
}

fn find_single_def_nn_locals(
    m: &IrMethod,
    nn_params: &HashSet<LocalVar>,
    nn_returns: &HashSet<MethodKey>,
    nn_fields: &HashSet<StaticFieldKey>,
) -> HashSet<LocalVar> {
    let mut assign_count: HashMap<LocalVar, usize> = HashMap::new();
    for b in &m.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignLocal { dst, .. } = s {
                *assign_count.entry(*dst).or_default() += 1;
            }
        }
    }
    let mut out = HashSet::new();
    if let Some(b0) = m.blocks.first() {
        let mut blk_locals = nn_params.clone();
        let mut blk_temps = HashSet::new();
        for s in &b0.stmts {
            if let IrStmt::AssignLocal { dst, value } = s
                && assign_count.get(dst).copied().unwrap_or(0) == 1
                && expr_is_definitely_non_null(
                    value,
                    &blk_locals,
                    &blk_temps,
                    nn_returns,
                    nn_fields,
                )
            {
                out.insert(*dst);
            }
            update_nn_stmt(s, &mut blk_locals, &mut blk_temps, nn_returns, nn_fields);
        }
    }
    out
}

/// Returns `true` for standard JDK methods whose `@lazarus/rt/jdk` implementation (and JVM spec)
/// is guaranteed to return a non-null reference or typed array.
pub fn is_known_non_null_jdk_method(owner: &str, name: &str) -> bool {
    match owner {
        "java/lang/String" => matches!(
            name,
            "valueOf"
                | "substring"
                | "toLowerCase"
                | "toUpperCase"
                | "trim"
                | "replace"
                | "toCharArray"
                | "getBytes"
                | "concat"
        ),
        "java/lang/StringBuffer" | "java/lang/StringBuilder" => {
            matches!(name, "append" | "toString")
        }
        "java/lang/Object"
        | "java/lang/Throwable"
        | "java/lang/Exception"
        | "java/lang/RuntimeException" => matches!(name, "toString" | "getClass"),
        "java/math/BigInteger" => matches!(name, "modPow" | "toByteArray" | "toString"),
        "java/net/InetAddress" => matches!(name, "getByName" | "getLocalHost" | "getHostName"),
        "java/net/URL" => matches!(name, "toString"),
        "java/io/File" => matches!(name, "getPath" | "getAbsolutePath"),
        "java/awt/Toolkit" => matches!(name, "getDefaultToolkit" | "createImage"),
        "java/awt/Graphics" => matches!(name, "getClip"),
        "java/awt/Component" | "java/awt/Container" | "java/awt/Panel" | "java/awt/Frame"
        | "java/awt/Window" | "java/awt/Canvas" | "java/applet/Applet" => {
            matches!(name, "getFontMetrics" | "createImage")
        }
        _ => false,
    }
}

fn expr_is_definitely_non_null(
    e: &IrExpr,
    nn_locals: &HashSet<LocalVar>,
    nn_temps: &HashSet<u32>,
    nn_returns: &HashSet<MethodKey>,
    nn_fields: &HashSet<StaticFieldKey>,
) -> bool {
    match e {
        IrExpr::This(_)
        | IrExpr::Alloc(_)
        | IrExpr::NewExternal { .. }
        | IrExpr::NewObject { .. }
        | IrExpr::NewArray { .. }
        | IrExpr::MultiANewArray { .. }
        | IrExpr::ArrayInit { .. }
        | IrExpr::StringConst(_)
        | IrExpr::StringConcat(_)
        | IrExpr::ClassConst(_) => true,
        IrExpr::GetStatic { field, .. } => {
            (field.owner == "java/lang/System" && field.name == "out")
                || nn_fields.contains(&(
                    field.owner.clone(),
                    field.name.clone(),
                    field.descriptor.clone(),
                ))
        }
        IrExpr::GetField { field, .. } => nn_fields.contains(&(
            field.owner.clone(),
            field.name.clone(),
            field.descriptor.clone(),
        )),
        IrExpr::Local(lv, _) => nn_locals.contains(lv),
        IrExpr::Temp(id, _) => nn_temps.contains(id),
        IrExpr::Invoke { method, .. } => {
            if is_known_non_null_jdk_method(&method.owner, &method.name) {
                return true;
            }
            nn_returns.contains(&(
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            ))
        }
        IrExpr::Ternary {
            then_expr,
            else_expr,
            ..
        } => {
            expr_is_definitely_non_null(then_expr, nn_locals, nn_temps, nn_returns, nn_fields)
                && expr_is_definitely_non_null(
                    else_expr, nn_locals, nn_temps, nn_returns, nn_fields,
                )
        }
        _ => false,
    }
}

fn update_nn_stmt(
    s: &IrStmt,
    nn_locals: &mut HashSet<LocalVar>,
    nn_temps: &mut HashSet<u32>,
    nn_returns: &HashSet<MethodKey>,
    nn_fields: &HashSet<StaticFieldKey>,
) {
    match s {
        IrStmt::AssignLocal { dst, value } => {
            if expr_is_definitely_non_null(value, nn_locals, nn_temps, nn_returns, nn_fields) {
                nn_locals.insert(*dst);
            } else {
                nn_locals.remove(dst);
            }
        }
        IrStmt::AssignTemp { id, value, .. } => {
            if expr_is_definitely_non_null(value, nn_locals, nn_temps, nn_returns, nn_fields) {
                nn_temps.insert(*id);
            } else {
                nn_temps.remove(id);
            }
        }
        _ => {}
    }
}

fn collect_called_methods_expr(e: &IrExpr, out: &mut HashSet<MethodKey>) {
    match e {
        IrExpr::Invoke {
            method,
            receiver,
            args,
            ..
        } => {
            out.insert((
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            ));
            if let Some(r) = receiver {
                collect_called_methods_expr(r, out);
            }
            for a in args {
                collect_called_methods_expr(a, out);
            }
        }
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            collect_called_methods_expr(lhs, out);
            collect_called_methods_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => collect_called_methods_expr(operand, out),
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            out.insert((class.clone(), "<init>".to_string(), ctor_desc.clone()));
            for a in args {
                collect_called_methods_expr(a, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_called_methods_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_called_methods_cond(cond, out);
            collect_called_methods_expr(then_expr, out);
            collect_called_methods_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_called_methods_stmt(s: &IrStmt, out: &mut HashSet<MethodKey>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_called_methods_expr(value, out),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_called_methods_expr(array, out);
            collect_called_methods_expr(index, out);
            collect_called_methods_expr(value, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_called_methods_expr(receiver, out);
            collect_called_methods_expr(value, out);
        }
    }
}

fn collect_called_methods_cond(c: &IrCondition, out: &mut HashSet<MethodKey>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_called_methods_expr(lhs, out);
            collect_called_methods_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_called_methods_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_called_methods_cond(a, out);
            collect_called_methods_cond(b, out);
        }
    }
}

fn collect_called_methods_term(t: &IrTerminator, out: &mut HashSet<MethodKey>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_called_methods_cond(cond, out),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_called_methods_expr(expr, out),
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn check_call_args_nn_expr(
    e: &IrExpr,
    nn_locals: &HashSet<LocalVar>,
    nn_temps: &HashSet<u32>,
    nn_params: &HashMap<MethodKey, BTreeSet<usize>>,
    nn_returns: &HashSet<MethodKey>,
    nn_fields: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
    to_remove: &mut Vec<(MethodKey, usize)>,
) {
    match e {
        IrExpr::Invoke {
            method,
            receiver,
            args,
            ..
        } => {
            if let Some(r) = receiver {
                check_call_args_nn_expr(
                    r, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
                );
            }
            for a in args {
                check_call_args_nn_expr(
                    a, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
                );
            }
            // Walk up the superclass chain so virtual calls typed on a subclass also validate
            // non-null parameter annotations on inherited superclass methods.
            let mut cur_cls = Some(method.owner.as_str());
            while let Some(c) = cur_cls {
                let key = (
                    c.to_string(),
                    method.name.clone(),
                    method.descriptor.clone(),
                );
                if let Some(indices) = nn_params.get(&key) {
                    for &idx in indices {
                        if let Some(arg) = args.get(idx)
                            && !expr_is_definitely_non_null(
                                arg, nn_locals, nn_temps, nn_returns, nn_fields,
                            )
                        {
                            to_remove.push((key.clone(), idx));
                        }
                    }
                    break;
                }
                cur_cls = hierarchy.superclass(c);
            }
        }
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            check_call_args_nn_expr(
                lhs, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
            check_call_args_nn_expr(
                rhs, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => {
            check_call_args_nn_expr(
                operand, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy,
                to_remove,
            );
        }
        IrExpr::NewObject {
            class,
            ctor_desc,
            args,
        } => {
            for a in args {
                check_call_args_nn_expr(
                    a, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
                );
            }
            let key = (class.clone(), "<init>".to_string(), ctor_desc.clone());
            if let Some(indices) = nn_params.get(&key) {
                for &idx in indices {
                    if let Some(arg) = args.get(idx)
                        && !expr_is_definitely_non_null(
                            arg, nn_locals, nn_temps, nn_returns, nn_fields,
                        )
                    {
                        to_remove.push((key.clone(), idx));
                    }
                }
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                check_call_args_nn_expr(
                    a, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
                );
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            check_call_args_nn_cond(
                cond, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
            check_call_args_nn_expr(
                then_expr, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy,
                to_remove,
            );
            check_call_args_nn_expr(
                else_expr, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy,
                to_remove,
            );
        }
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn check_call_args_nn_stmt(
    s: &IrStmt,
    nn_locals: &HashSet<LocalVar>,
    nn_temps: &HashSet<u32>,
    nn_params: &HashMap<MethodKey, BTreeSet<usize>>,
    nn_returns: &HashSet<MethodKey>,
    nn_fields: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
    to_remove: &mut Vec<(MethodKey, usize)>,
) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => check_call_args_nn_expr(
            value, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
        ),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            check_call_args_nn_expr(
                array, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
            check_call_args_nn_expr(
                index, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
            check_call_args_nn_expr(
                value, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            check_call_args_nn_expr(
                receiver, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy,
                to_remove,
            );
            check_call_args_nn_expr(
                value, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_call_args_nn_cond(
    c: &IrCondition,
    nn_locals: &HashSet<LocalVar>,
    nn_temps: &HashSet<u32>,
    nn_params: &HashMap<MethodKey, BTreeSet<usize>>,
    nn_returns: &HashSet<MethodKey>,
    nn_fields: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
    to_remove: &mut Vec<(MethodKey, usize)>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            check_call_args_nn_expr(
                lhs, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
            check_call_args_nn_expr(
                rhs, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
        }
        IrCondition::IsNull { expr, .. } => check_call_args_nn_expr(
            expr, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
        ),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            check_call_args_nn_cond(
                a, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
            check_call_args_nn_cond(
                b, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn check_call_args_nn_term(
    t: &IrTerminator,
    nn_locals: &HashSet<LocalVar>,
    nn_temps: &HashSet<u32>,
    nn_params: &HashMap<MethodKey, BTreeSet<usize>>,
    nn_returns: &HashSet<MethodKey>,
    nn_fields: &HashSet<StaticFieldKey>,
    hierarchy: &ClassHierarchy,
    to_remove: &mut Vec<(MethodKey, usize)>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => check_call_args_nn_cond(
            cond, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
        ),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => check_call_args_nn_expr(
            expr, nn_locals, nn_temps, nn_params, nn_returns, nn_fields, hierarchy, to_remove,
        ),
        _ => {}
    }
}

/// Computes which parameter slots are never reassigned in the method body so the TS emitter can
/// reference `arg0`, `arg1`, ... directly without generating redundant `let var1 = arg0;` shadows.
pub fn find_readonly_params(method: &IrMethod) -> BTreeMap<LocalVar, usize> {
    let mut written: HashSet<LocalVar> = HashSet::new();
    for b in &method.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignLocal { dst, .. } = s {
                written.insert(*dst);
            }
            collect_postinc_locals_stmt(s, &mut written);
        }
        collect_postinc_locals_term(&b.terminator, &mut written);
    }
    let mut readonly = BTreeMap::new();
    for (idx, p) in method.params.iter().enumerate() {
        let lv = LocalVar {
            slot: p.slot,
            bucket: p.ir_type.bucket(),
        };
        if !written.contains(&lv) {
            readonly.insert(lv, idx);
        }
    }
    readonly
}

fn collect_postinc_locals_expr(e: &IrExpr, written: &mut HashSet<LocalVar>) {
    match e {
        IrExpr::PostIncLocal { var, .. } => {
            written.insert(*var);
        }
        IrExpr::PostIncField { receiver, .. }
        | IrExpr::UnOp {
            operand: receiver, ..
        }
        | IrExpr::ArrayLength(receiver)
        | IrExpr::GetField { receiver, .. }
        | IrExpr::NewArray {
            length: receiver, ..
        }
        | IrExpr::CheckCast { expr: receiver, .. }
        | IrExpr::InstanceOf { expr: receiver, .. } => {
            collect_postinc_locals_expr(receiver, written);
        }
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            collect_postinc_locals_expr(lhs, written);
            collect_postinc_locals_expr(rhs, written);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_postinc_locals_expr(r, written);
            }
            for a in args {
                collect_postinc_locals_expr(a, written);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_postinc_locals_expr(a, written);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_postinc_locals_cond(cond, written);
            collect_postinc_locals_expr(then_expr, written);
            collect_postinc_locals_expr(else_expr, written);
        }
        _ => {}
    }
}

fn collect_postinc_locals_stmt(s: &IrStmt, written: &mut HashSet<LocalVar>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_postinc_locals_expr(value, written),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_postinc_locals_expr(array, written);
            collect_postinc_locals_expr(index, written);
            collect_postinc_locals_expr(value, written);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_postinc_locals_expr(receiver, written);
            collect_postinc_locals_expr(value, written);
        }
    }
}

fn collect_postinc_locals_cond(c: &IrCondition, written: &mut HashSet<LocalVar>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_postinc_locals_expr(lhs, written);
            collect_postinc_locals_expr(rhs, written);
        }
        IrCondition::IsNull { expr, .. } => collect_postinc_locals_expr(expr, written),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_postinc_locals_cond(a, written);
            collect_postinc_locals_cond(b, written);
        }
    }
}

fn collect_postinc_locals_term(t: &IrTerminator, written: &mut HashSet<LocalVar>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_postinc_locals_cond(cond, written),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_postinc_locals_expr(expr, written),
        _ => {}
    }
}

/// Detects pure static binary bitwise wrapper methods (`static int f(int a, int b) { return a & b; }`
/// and `|` / `^`, plus `long` variants) generated by Jagex's obfuscator (OpenRS2 `BitwiseOpTransformer`),
/// inlines every static call site back into a native `IrExpr::BinOp`, and returns the inlined
/// `MethodKey`s so the emitter can omit the now-dead wrapper declarations.
pub fn inline_bitwise_op_wrappers(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
) -> HashSet<MethodKey> {
    use crate::types::BinOp;

    let mut wrappers: HashMap<MethodKey, (BinOp, IrType)> = HashMap::new();
    for (cf, class_irs) in classes.iter().zip(lifted_by_class.iter()) {
        if cf.this_class == "sign/signlink" {
            continue;
        }
        for ir in class_irs {
            if !ir.is_static || ir.method_name == "<clinit>" || ir.params.len() != 2 {
                continue;
            }
            if ir.descriptor != "(II)I" && ir.descriptor != "(JJ)J" {
                continue;
            }
            if ir.blocks.len() != 1
                || !ir.blocks[0].stmts.is_empty()
                || !ir.blocks[0].exception_edges.is_empty()
            {
                continue;
            }
            if let IrTerminator::Return(Some(IrExpr::BinOp { op, lhs, rhs, ty })) =
                &ir.blocks[0].terminator
            {
                let is_bitwise = matches!(
                    op,
                    BinOp::IAnd | BinOp::IOr | BinOp::IXor | BinOp::LAnd | BinOp::LOr | BinOp::LXor
                );
                if !is_bitwise {
                    continue;
                }
                let p0 = LocalVar {
                    slot: ir.params[0].slot,
                    bucket: ir.params[0].ir_type.bucket(),
                };
                let p1 = LocalVar {
                    slot: ir.params[1].slot,
                    bucket: ir.params[1].ir_type.bucket(),
                };
                let matches_params = matches!(
                    (lhs.as_ref(), rhs.as_ref()),
                    (IrExpr::Local(a, _), IrExpr::Local(b, _))
                        if (*a == p0 && *b == p1) || (*a == p1 && *b == p0)
                );
                if matches_params {
                    wrappers.insert(
                        (
                            cf.this_class.clone(),
                            ir.method_name.clone(),
                            ir.descriptor.clone(),
                        ),
                        (*op, ty.clone()),
                    );
                }
            }
        }
    }

    if wrappers.is_empty() {
        return HashSet::new();
    }

    for class_irs in lifted_by_class.iter_mut() {
        for ir in class_irs.iter_mut() {
            for b in &mut ir.blocks {
                for s in &mut b.stmts {
                    inline_wrappers_stmt(s, &wrappers);
                }
                inline_wrappers_term(&mut b.terminator, &wrappers);
            }
        }
    }

    wrappers.into_keys().collect()
}

fn inline_wrappers_expr(
    e: &mut IrExpr,
    wrappers: &HashMap<MethodKey, (crate::types::BinOp, IrType)>,
) {
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            inline_wrappers_expr(lhs, wrappers);
            inline_wrappers_expr(rhs, wrappers);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => {
            inline_wrappers_expr(operand, wrappers);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            inline_wrappers_expr(array, wrappers);
            inline_wrappers_expr(index, wrappers);
        }
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if let Some(r) = receiver {
                inline_wrappers_expr(r, wrappers);
            }
            for a in args.iter_mut() {
                inline_wrappers_expr(a, wrappers);
            }
            if *kind == InvokeKind::Static && args.len() == 2 {
                let key = (
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                );
                if let Some((op, ty)) = wrappers.get(&key) {
                    let rhs = args.pop().unwrap();
                    let lhs = args.pop().unwrap();
                    *e = IrExpr::BinOp {
                        op: *op,
                        lhs: Box::new(lhs),
                        rhs: Box::new(rhs),
                        ty: ty.clone(),
                    };
                }
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args.iter_mut() {
                inline_wrappers_expr(a, wrappers);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            inline_wrappers_cond(cond, wrappers);
            inline_wrappers_expr(then_expr, wrappers);
            inline_wrappers_expr(else_expr, wrappers);
        }
        _ => {}
    }
}

fn inline_wrappers_cond(
    c: &mut IrCondition,
    wrappers: &HashMap<MethodKey, (crate::types::BinOp, IrType)>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            inline_wrappers_expr(lhs, wrappers);
            inline_wrappers_expr(rhs, wrappers);
        }
        IrCondition::IsNull { expr, .. } => inline_wrappers_expr(expr, wrappers),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            inline_wrappers_cond(a, wrappers);
            inline_wrappers_cond(b, wrappers);
        }
    }
}

fn inline_wrappers_stmt(
    s: &mut IrStmt,
    wrappers: &HashMap<MethodKey, (crate::types::BinOp, IrType)>,
) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => inline_wrappers_expr(value, wrappers),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            inline_wrappers_expr(array, wrappers);
            inline_wrappers_expr(index, wrappers);
            inline_wrappers_expr(value, wrappers);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            inline_wrappers_expr(receiver, wrappers);
            inline_wrappers_expr(value, wrappers);
        }
    }
}

fn inline_wrappers_term(
    t: &mut IrTerminator,
    wrappers: &HashMap<MethodKey, (crate::types::BinOp, IrType)>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => inline_wrappers_cond(cond, wrappers),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => inline_wrappers_expr(expr, wrappers),
        _ => {}
    }
}

/// Semantics-preserving integer/bitwise deobfuscation (OpenRS2 `BitShiftTransformer`,
/// complement-comparison unwrapping, double-negation & sign normalization, constant folding):
/// - Masks constant `int` shifts with `& 31` and `long` shifts with `& 63`
/// - Unwraps `(~a) op (~b)` -> `a flip(op) b`, `(~a) op C` -> `a flip(op) (~C)` (for `int` and `long`)
/// - Collapses `~(~x)` -> `x`, `-(-x)` -> `x`, `x - (-C)` -> `x + C`, `x + (-C)` -> `x - C`,
///   `x - (-y)` -> `x + y`, `x + (-y)` -> `x - y`, `(-x) + y` -> `y - x` (when pure)
/// - Folds pure integer/long constant arithmetic and associative constant offsets
/// - Puts reference and numeric literals on the right of comparisons
pub fn simplify_int_obfuscations(method: &mut IrMethod) -> bool {
    let mut changed = false;
    for b in &mut method.blocks {
        for s in &mut b.stmts {
            changed |= simplify_int_stmt(s);
        }
        changed |= simplify_int_term(&mut b.terminator);
    }
    if decode_encoded_locals(method) {
        changed = true;
        for b in &mut method.blocks {
            for s in &mut b.stmts {
                simplify_int_stmt(s);
            }
            simplify_int_term(&mut b.terminator);
        }
    }
    changed
}

/// Decodes single-definition local variables assigned an encoded product `v = x * E` (for a
/// random odd 32-bit/64-bit multiplier `E`) whenever every read of `v` occurs inside a product
/// with `D = inv(E)` (either directly `v * D` or inside a sum `(other + v) * D`).
fn decode_encoded_locals(method: &mut IrMethod) -> bool {
    use crate::temps::{stmt_exprs, stmt_exprs_mut, term_visit, visit_exprs_pub};
    use crate::types::{BinOp, LocalVar, UnOp};
    use field_multipliers::{Width, random_factor};

    let param_slots: HashSet<u16> = method.params.iter().map(|p| p.slot).collect();
    let mut writes: HashMap<LocalVar, usize> = HashMap::new();
    let mut post_inc: HashSet<LocalVar> = HashSet::new();
    let mut cand_def: HashMap<LocalVar, (Width, i64, i64)> = HashMap::new();

    for b in &method.blocks {
        for s in &b.stmts {
            if let IrStmt::AssignLocal { dst, value } = s {
                *writes.entry(*dst).or_insert(0) += 1;
                if !param_slots.contains(&dst.slot) {
                    if let Some(width) = Width::of_product(value)
                        && let Some((enc, _)) = width.product(value)
                        && random_factor(width, enc)
                    {
                        cand_def.insert(*dst, (width, enc, width.inverse(enc)));
                    }
                }
            }
            for e in stmt_exprs(s) {
                visit_exprs_pub(e, &mut |sub| {
                    if let IrExpr::PostIncLocal { var, .. } = sub {
                        post_inc.insert(*var);
                    }
                });
            }
        }
        term_visit(&b.terminator, &mut |sub| {
            if let IrExpr::PostIncLocal { var, .. } = sub {
                post_inc.insert(*var);
            }
        });
    }

    cand_def.retain(|var, _| writes.get(var) == Some(&1) && !post_inc.contains(var));
    if cand_def.is_empty() {
        return false;
    }

    // Count total reads and reads covered by an enclosing `* dec` (directly or through a sum/neg
    // tree whose other leaves absorb `dec` or are other candidate locals).
    let mut total_reads: HashMap<LocalVar, usize> = HashMap::new();
    let mut covered_reads: HashMap<LocalVar, usize> = HashMap::new();

    fn mark_covered_in_sum(
        e: &IrExpr,
        width: Width,
        dec: i64,
        cand_def: &HashMap<LocalVar, (Width, i64, i64)>,
        covered: &mut HashMap<LocalVar, usize>,
    ) {
        match e {
            IrExpr::Local(v, _) => {
                if cand_def.get(v) == Some(&(width, width.inverse(dec), dec)) {
                    *covered.entry(*v).or_insert(0) += 1;
                }
            }
            IrExpr::UnOp { op, operand, .. }
                if matches!(
                    (width, op),
                    (Width::Int, UnOp::INeg) | (Width::Long, UnOp::LNeg)
                ) =>
            {
                mark_covered_in_sum(operand, width, dec, cand_def, covered);
            }
            IrExpr::BinOp { op, lhs, rhs, .. }
                if matches!(
                    (width, op),
                    (Width::Int, BinOp::IAdd | BinOp::ISub)
                        | (Width::Long, BinOp::LAdd | BinOp::LSub)
                ) =>
            {
                mark_covered_in_sum(lhs, width, dec, cand_def, covered);
                mark_covered_in_sum(rhs, width, dec, cand_def, covered);
            }
            _ => {}
        }
    }

    let mut scan_expr = |e: &IrExpr| {
        if let IrExpr::Local(v, _) = e
            && cand_def.contains_key(v)
        {
            *total_reads.entry(*v).or_insert(0) += 1;
        } else if let Some(width) = Width::of_product(e)
            && let Some((factor, inner)) = width.product(e)
            && random_factor(width, factor)
        {
            mark_covered_in_sum(inner, width, factor, &cand_def, &mut covered_reads);
        }
    };

    for b in &method.blocks {
        for s in &b.stmts {
            for e in stmt_exprs(s) {
                visit_exprs_pub(e, &mut scan_expr);
            }
        }
        term_visit(&b.terminator, &mut scan_expr);
    }

    let decoded: HashMap<LocalVar, (Width, i64, i64)> = cand_def
        .into_iter()
        .filter(|(v, _)| {
            let total = total_reads.get(v).copied().unwrap_or(0);
            let cov = covered_reads.get(v).copied().unwrap_or(0);
            total > 0 && total == cov
        })
        .collect();
    if decoded.is_empty() {
        return false;
    }

    fn reencode_reads(e: &mut IrExpr, decoded: &HashMap<LocalVar, (Width, i64, i64)>) {
        if let IrExpr::Local(v, _) = e
            && let Some(&(width, enc, _)) = decoded.get(v)
        {
            width.scale(e, enc);
            return;
        }
        rewrite_child_exprs(e, &mut |child| reencode_reads(child, decoded));
    }

    for b in &mut method.blocks {
        for s in &mut b.stmts {
            for e in stmt_exprs_mut(s) {
                reencode_reads(e, &decoded);
            }
            if let IrStmt::AssignLocal { dst, value } = s
                && let Some(&(width, _, dec)) = decoded.get(dst)
            {
                width.scale(value, dec);
            }
        }
        match &mut b.terminator {
            IrTerminator::CondBranch { cond, .. } => {
                rewrite_cond_children(cond, &mut |e| reencode_reads(e, &decoded));
            }
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => reencode_reads(expr, &decoded),
            _ => {}
        }
    }
    true
}

fn flip_cmp(op: CmpOp) -> CmpOp {
    match op {
        CmpOp::Eq => CmpOp::Eq,
        CmpOp::Ne => CmpOp::Ne,
        CmpOp::Lt => CmpOp::Gt,
        CmpOp::Le => CmpOp::Ge,
        CmpOp::Gt => CmpOp::Lt,
        CmpOp::Ge => CmpOp::Le,
    }
}

fn extract_int_not(e: &IrExpr) -> Option<&IrExpr> {
    if let IrExpr::BinOp {
        op: crate::types::BinOp::IXor,
        lhs,
        rhs,
        ..
    } = e
    {
        if matches!(rhs.as_ref(), IrExpr::IntConst(-1)) {
            return Some(lhs.as_ref());
        }
        if matches!(lhs.as_ref(), IrExpr::IntConst(-1)) {
            return Some(rhs.as_ref());
        }
    }
    None
}

fn extract_long_not(e: &IrExpr) -> Option<&IrExpr> {
    if let IrExpr::BinOp {
        op: crate::types::BinOp::LXor,
        lhs,
        rhs,
        ..
    } = e
    {
        if matches!(rhs.as_ref(), IrExpr::LongConst(-1)) {
            return Some(lhs.as_ref());
        }
        if matches!(lhs.as_ref(), IrExpr::LongConst(-1)) {
            return Some(rhs.as_ref());
        }
    }
    None
}

fn simplify_int_expr(e: &mut IrExpr) -> bool {
    use crate::types::{BinOp, UnOp};
    let mut changed = false;

    // 1. Recurse bottom-up
    match e {
        IrExpr::BinOp { lhs, rhs, .. } => {
            changed |= simplify_int_expr(lhs);
            changed |= simplify_int_expr(rhs);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => {
            changed |= simplify_int_expr(operand);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            changed |= simplify_int_expr(array);
            changed |= simplify_int_expr(index);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                changed |= simplify_int_expr(r);
            }
            for a in args.iter_mut() {
                changed |= simplify_int_expr(a);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args.iter_mut() {
                changed |= simplify_int_expr(a);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            changed |= simplify_int_cond(cond);
            changed |= simplify_int_expr(then_expr);
            changed |= simplify_int_expr(else_expr);
        }
        _ => {}
    }

    // 2. Local rewrite fixed-point on this node
    loop {
        let mut step = false;
        let mut replacement: Option<IrExpr> = None;
        match e {
            IrExpr::UnOp { op, operand, .. } => match op {
                UnOp::INeg => {
                    if let IrExpr::IntConst(c) = operand.as_ref() {
                        replacement = Some(IrExpr::IntConst(c.wrapping_neg()));
                    } else if let IrExpr::UnOp {
                        op: UnOp::INeg,
                        operand: inner,
                        ..
                    } = operand.as_ref()
                    {
                        replacement = Some((**inner).clone());
                    }
                }
                UnOp::LNeg => {
                    if let IrExpr::LongConst(c) = operand.as_ref() {
                        replacement = Some(IrExpr::LongConst(c.wrapping_neg()));
                    } else if let IrExpr::UnOp {
                        op: UnOp::LNeg,
                        operand: inner,
                        ..
                    } = operand.as_ref()
                    {
                        replacement = Some((**inner).clone());
                    }
                }
                UnOp::I2B => {
                    if let IrExpr::IntConst(c) = operand.as_ref() {
                        replacement = Some(IrExpr::IntConst((*c as i8) as i32));
                    }
                }
                UnOp::I2S => {
                    if let IrExpr::IntConst(c) = operand.as_ref() {
                        replacement = Some(IrExpr::IntConst((*c as i16) as i32));
                    }
                }
                UnOp::I2C => {
                    if let IrExpr::IntConst(c) = operand.as_ref() {
                        replacement = Some(IrExpr::IntConst((*c as u16) as i32));
                    }
                }
                UnOp::L2I => {
                    // Only lower `L2I(LAdd/LSub(I2L(x), ...))` (where an `int` was widened to `long`
                    // solely for an obfuscated `int` update) -- never lower `L2I(LSub(longA, longField * D64))`,
                    // which would truncate a 64-bit field decoder before `field_multipliers` sees it.
                    fn lower_l2i_inner(e: &IrExpr) -> Option<IrExpr> {
                        match e {
                            IrExpr::LongConst(c) => Some(IrExpr::IntConst(*c as i32)),
                            IrExpr::UnOp {
                                op: UnOp::I2L,
                                operand: inner,
                                ..
                            } => Some((**inner).clone()),
                            IrExpr::BinOp {
                                op: inner_op @ (BinOp::LAdd | BinOp::LSub | BinOp::LMul),
                                lhs,
                                rhs,
                                ..
                            } if matches!(
                                lhs.as_ref(),
                                IrExpr::LongConst(_) | IrExpr::UnOp { op: UnOp::I2L, .. }
                            ) || matches!(
                                rhs.as_ref(),
                                IrExpr::LongConst(_) | IrExpr::UnOp { op: UnOp::I2L, .. }
                            ) =>
                            {
                                let iop = match inner_op {
                                    BinOp::LAdd => BinOp::IAdd,
                                    BinOp::LSub => BinOp::ISub,
                                    BinOp::LMul => BinOp::IMul,
                                    _ => unreachable!(),
                                };
                                let wrap = |sub: &IrExpr| {
                                    lower_l2i_inner(sub).unwrap_or_else(|| IrExpr::UnOp {
                                        op: UnOp::L2I,
                                        operand: Box::new(sub.clone()),
                                        ty: IrType::Int,
                                    })
                                };
                                Some(IrExpr::BinOp {
                                    op: iop,
                                    lhs: Box::new(wrap(lhs)),
                                    rhs: Box::new(wrap(rhs)),
                                    ty: IrType::Int,
                                })
                            }
                            _ => None,
                        }
                    }
                    replacement = match operand.as_ref() {
                        IrExpr::LongConst(c) => Some(IrExpr::IntConst(*c as i32)),
                        IrExpr::UnOp {
                            op: UnOp::I2L,
                            operand: inner,
                            ..
                        } => Some((**inner).clone()),
                        IrExpr::BinOp {
                            op: BinOp::LAdd | BinOp::LSub,
                            lhs,
                            rhs,
                            ..
                        } if matches!(lhs.as_ref(), IrExpr::UnOp { op: UnOp::I2L, .. })
                            || matches!(rhs.as_ref(), IrExpr::UnOp { op: UnOp::I2L, .. }) =>
                        {
                            lower_l2i_inner(operand.as_ref())
                        }
                        _ => None,
                    };
                }
                _ => {}
            },
            IrExpr::BinOp { op, lhs, rhs, ty } => {
                // a) Normalize shift amounts (`& 31` for int, `& 63` for long)
                match op {
                    BinOp::IShl | BinOp::IShr | BinOp::IUShr => {
                        if let IrExpr::IntConst(c) = rhs.as_mut() {
                            let masked = *c & 31;
                            if *c != masked {
                                *c = masked;
                                step = true;
                            }
                        }
                    }
                    BinOp::LShl | BinOp::LShr | BinOp::LUShr => {
                        if let IrExpr::IntConst(c) = rhs.as_mut() {
                            let masked = *c & 63;
                            if *c != masked {
                                *c = masked;
                                step = true;
                            }
                        }
                    }
                    _ => {}
                }

                // b) Constant folding
                if !step && replacement.is_none() {
                    replacement = match (&*op, lhs.as_ref(), rhs.as_ref()) {
                        (BinOp::IAdd, IrExpr::IntConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::IntConst(a.wrapping_add(*b)))
                        }
                        (BinOp::ISub, IrExpr::IntConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::IntConst(a.wrapping_sub(*b)))
                        }
                        (BinOp::IMul, IrExpr::IntConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::IntConst(a.wrapping_mul(*b)))
                        }
                        (BinOp::IAnd, IrExpr::IntConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::IntConst(a & b))
                        }
                        (BinOp::IOr, IrExpr::IntConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::IntConst(a | b))
                        }
                        (BinOp::IXor, IrExpr::IntConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::IntConst(a ^ b))
                        }
                        (BinOp::IShl, IrExpr::IntConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::IntConst(a.wrapping_shl((*b & 31) as u32)))
                        }
                        (BinOp::IShr, IrExpr::IntConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::IntConst(a.wrapping_shr((*b & 31) as u32)))
                        }
                        (BinOp::IUShr, IrExpr::IntConst(a), IrExpr::IntConst(b)) => Some(
                            IrExpr::IntConst(((*a as u32).wrapping_shr((*b & 31) as u32)) as i32),
                        ),
                        (BinOp::LAdd, IrExpr::LongConst(a), IrExpr::LongConst(b)) => {
                            Some(IrExpr::LongConst(a.wrapping_add(*b)))
                        }
                        (BinOp::LSub, IrExpr::LongConst(a), IrExpr::LongConst(b)) => {
                            Some(IrExpr::LongConst(a.wrapping_sub(*b)))
                        }
                        (BinOp::LMul, IrExpr::LongConst(a), IrExpr::LongConst(b)) => {
                            Some(IrExpr::LongConst(a.wrapping_mul(*b)))
                        }
                        (BinOp::LAnd, IrExpr::LongConst(a), IrExpr::LongConst(b)) => {
                            Some(IrExpr::LongConst(a & b))
                        }
                        (BinOp::LOr, IrExpr::LongConst(a), IrExpr::LongConst(b)) => {
                            Some(IrExpr::LongConst(a | b))
                        }
                        (BinOp::LXor, IrExpr::LongConst(a), IrExpr::LongConst(b)) => {
                            Some(IrExpr::LongConst(a ^ b))
                        }
                        (BinOp::LShl, IrExpr::LongConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::LongConst(a.wrapping_shl((*b & 63) as u32)))
                        }
                        (BinOp::LShr, IrExpr::LongConst(a), IrExpr::IntConst(b)) => {
                            Some(IrExpr::LongConst(a.wrapping_shr((*b & 63) as u32)))
                        }
                        (BinOp::LUShr, IrExpr::LongConst(a), IrExpr::IntConst(b)) => Some(
                            IrExpr::LongConst(((*a as u64).wrapping_shr((*b & 63) as u32)) as i64),
                        ),
                        _ => None,
                    };
                }

                // b2) A constant shift of `x op C` (`&`, `|`, `^`) is `(x shift s) op (C shift s)`,
                // bit for bit. When `C` has bits the shift discards, the obfuscator hid
                // `(x >>> s) | K` as `(x | (K << s | junk)) >>> s`: distribute to drop them.
                if !step
                    && replacement.is_none()
                    && matches!(op, BinOp::IShl | BinOp::IShr | BinOp::IUShr)
                    && let IrExpr::IntConst(s) = rhs.as_ref()
                    && (1..32).contains(s)
                    && let IrExpr::BinOp {
                        op: inner_op @ (BinOp::IAnd | BinOp::IOr | BinOp::IXor),
                        lhs: il,
                        rhs: ir,
                        ty: inner_ty,
                    } = lhs.as_ref()
                {
                    let (x, c) = match (il.as_ref(), ir.as_ref()) {
                        (x, IrExpr::IntConst(c)) | (IrExpr::IntConst(c), x) => (Some(x), *c),
                        _ => (None, 0),
                    };
                    let s = *s as u32;
                    let shift = |v: i32| -> i32 {
                        match op {
                            BinOp::IShl => v.wrapping_shl(s),
                            BinOp::IShr => v.wrapping_shr(s),
                            _ => ((v as u32) >> s) as i32,
                        }
                    };
                    let discarded = match op {
                        BinOp::IShl => (c as u32) & !(u32::MAX >> s),
                        _ => (c as u32) & ((1u32 << s) - 1),
                    };
                    if let Some(x) = x
                        && discarded != 0
                    {
                        replacement = Some(IrExpr::BinOp {
                            op: *inner_op,
                            lhs: Box::new(IrExpr::BinOp {
                                op: *op,
                                lhs: Box::new(x.clone()),
                                rhs: Box::new(IrExpr::IntConst(s as i32)),
                                ty: ty.clone(),
                            }),
                            rhs: Box::new(IrExpr::IntConst(shift(c))),
                            ty: inner_ty.clone(),
                        });
                    }
                }

                // c) Double bitwise complement `~(~x)` -> `x`
                if !step && replacement.is_none() {
                    if *op == BinOp::IXor {
                        if matches!(rhs.as_ref(), IrExpr::IntConst(-1))
                            && let Some(inner) = extract_int_not(lhs.as_ref())
                        {
                            replacement = Some(inner.clone());
                        } else if matches!(lhs.as_ref(), IrExpr::IntConst(-1))
                            && let Some(inner) = extract_int_not(rhs.as_ref())
                        {
                            replacement = Some(inner.clone());
                        }
                    } else if *op == BinOp::LXor {
                        if matches!(rhs.as_ref(), IrExpr::LongConst(-1))
                            && let Some(inner) = extract_long_not(lhs.as_ref())
                        {
                            replacement = Some(inner.clone());
                        } else if matches!(lhs.as_ref(), IrExpr::LongConst(-1))
                            && let Some(inner) = extract_long_not(rhs.as_ref())
                        {
                            replacement = Some(inner.clone());
                        }
                    }
                }

                // d) Identities (`x + 0`, `x - 0`, `x ^ 0`, `x | 0`, `x << 0`, `x >> 0`)
                if !step && replacement.is_none() {
                    replacement = match (&*op, lhs.as_ref(), rhs.as_ref()) {
                        (
                            BinOp::IAdd
                            | BinOp::ISub
                            | BinOp::IXor
                            | BinOp::IOr
                            | BinOp::IShl
                            | BinOp::IShr,
                            _,
                            IrExpr::IntConst(0),
                        ) => Some((**lhs).clone()),
                        (BinOp::IAdd | BinOp::IXor | BinOp::IOr, IrExpr::IntConst(0), _) => {
                            Some((**rhs).clone())
                        }
                        (
                            BinOp::LAdd | BinOp::LSub | BinOp::LXor | BinOp::LOr,
                            _,
                            IrExpr::LongConst(0),
                        ) => Some((**lhs).clone()),
                        (BinOp::LAdd | BinOp::LXor | BinOp::LOr, IrExpr::LongConst(0), _) => {
                            Some((**rhs).clone())
                        }
                        (BinOp::LShl | BinOp::LShr | BinOp::LUShr, _, IrExpr::IntConst(0)) => {
                            Some((**lhs).clone())
                        }
                        _ => None,
                    };
                }

                // e) Sign & negation normalization for IAdd/ISub and LAdd/LSub
                if !step && replacement.is_none() {
                    match *op {
                        BinOp::ISub => {
                            if let IrExpr::IntConst(c) = rhs.as_ref()
                                && *c < 0
                                && *c != i32::MIN
                            {
                                *op = BinOp::IAdd;
                                **rhs = IrExpr::IntConst(-*c);
                                step = true;
                            } else if let IrExpr::UnOp {
                                op: UnOp::INeg,
                                operand,
                                ..
                            } = rhs.as_ref()
                            {
                                *op = BinOp::IAdd;
                                **rhs = (**operand).clone();
                                step = true;
                            }
                        }
                        BinOp::IAdd => {
                            if let IrExpr::IntConst(c) = rhs.as_ref()
                                && *c < 0
                                && *c != i32::MIN
                            {
                                *op = BinOp::ISub;
                                **rhs = IrExpr::IntConst(-*c);
                                step = true;
                            } else if let IrExpr::UnOp {
                                op: UnOp::INeg,
                                operand,
                                ..
                            } = rhs.as_ref()
                            {
                                *op = BinOp::ISub;
                                **rhs = (**operand).clone();
                                step = true;
                            } else if let IrExpr::IntConst(c) = lhs.as_ref()
                                && *c < 0
                                && *c != i32::MIN
                                && !expr_has_side_effect(rhs)
                            {
                                let pos = -*c;
                                let inner_rhs = (**rhs).clone();
                                *op = BinOp::ISub;
                                **lhs = inner_rhs;
                                **rhs = IrExpr::IntConst(pos);
                                step = true;
                            } else if let IrExpr::UnOp {
                                op: UnOp::INeg,
                                operand,
                                ..
                            } = lhs.as_ref()
                                && !expr_has_side_effect(operand)
                                && !expr_has_side_effect(rhs)
                            {
                                let x = (**operand).clone();
                                let y = (**rhs).clone();
                                *op = BinOp::ISub;
                                **lhs = y;
                                **rhs = x;
                                step = true;
                            }
                        }
                        BinOp::LSub => {
                            if let IrExpr::LongConst(c) = rhs.as_ref()
                                && *c < 0
                                && *c != i64::MIN
                            {
                                *op = BinOp::LAdd;
                                **rhs = IrExpr::LongConst(-*c);
                                step = true;
                            } else if let IrExpr::UnOp {
                                op: UnOp::LNeg,
                                operand,
                                ..
                            } = rhs.as_ref()
                            {
                                *op = BinOp::LAdd;
                                **rhs = (**operand).clone();
                                step = true;
                            }
                        }
                        BinOp::LAdd => {
                            if let IrExpr::LongConst(c) = rhs.as_ref()
                                && *c < 0
                                && *c != i64::MIN
                            {
                                *op = BinOp::LSub;
                                **rhs = IrExpr::LongConst(-*c);
                                step = true;
                            } else if let IrExpr::UnOp {
                                op: UnOp::LNeg,
                                operand,
                                ..
                            } = rhs.as_ref()
                            {
                                *op = BinOp::LSub;
                                **rhs = (**operand).clone();
                                step = true;
                            } else if let IrExpr::LongConst(c) = lhs.as_ref()
                                && *c < 0
                                && *c != i64::MIN
                                && !expr_has_side_effect(rhs)
                            {
                                let pos = -*c;
                                let inner_rhs = (**rhs).clone();
                                *op = BinOp::LSub;
                                **lhs = inner_rhs;
                                **rhs = IrExpr::LongConst(pos);
                                step = true;
                            } else if let IrExpr::UnOp {
                                op: UnOp::LNeg,
                                operand,
                                ..
                            } = lhs.as_ref()
                                && !expr_has_side_effect(operand)
                                && !expr_has_side_effect(rhs)
                            {
                                let x = (**operand).clone();
                                let y = (**rhs).clone();
                                *op = BinOp::LSub;
                                **lhs = y;
                                **rhs = x;
                                step = true;
                            }
                        }
                        _ => {}
                    }
                }

                // f) Associative int constant folding for nested IAdd / ISub
                if !step && replacement.is_none() {
                    replacement = match (&*op, lhs.as_ref(), rhs.as_ref()) {
                        (
                            BinOp::IAdd,
                            IrExpr::IntConst(c1),
                            IrExpr::BinOp {
                                op: BinOp::IAdd,
                                lhs: il,
                                rhs: ir,
                                ..
                            },
                        ) => {
                            if let IrExpr::IntConst(c2) = il.as_ref() {
                                Some(IrExpr::BinOp {
                                    op: BinOp::IAdd,
                                    lhs: Box::new(IrExpr::IntConst(c1.wrapping_add(*c2))),
                                    rhs: ir.clone(),
                                    ty: ty.clone(),
                                })
                            } else if let IrExpr::IntConst(c2) = ir.as_ref() {
                                Some(IrExpr::BinOp {
                                    op: BinOp::IAdd,
                                    lhs: il.clone(),
                                    rhs: Box::new(IrExpr::IntConst(c1.wrapping_add(*c2))),
                                    ty: ty.clone(),
                                })
                            } else {
                                None
                            }
                        }
                        (
                            BinOp::IAdd,
                            IrExpr::IntConst(c1),
                            IrExpr::BinOp {
                                op: BinOp::ISub,
                                lhs: il,
                                rhs: ir,
                                ..
                            },
                        ) => {
                            if let IrExpr::IntConst(c2) = il.as_ref() {
                                Some(IrExpr::BinOp {
                                    op: BinOp::ISub,
                                    lhs: Box::new(IrExpr::IntConst(c1.wrapping_add(*c2))),
                                    rhs: ir.clone(),
                                    ty: ty.clone(),
                                })
                            } else if let IrExpr::IntConst(c2) = ir.as_ref() {
                                Some(IrExpr::BinOp {
                                    op: BinOp::IAdd,
                                    lhs: il.clone(),
                                    rhs: Box::new(IrExpr::IntConst(c1.wrapping_sub(*c2))),
                                    ty: ty.clone(),
                                })
                            } else {
                                None
                            }
                        }
                        (
                            BinOp::IAdd,
                            IrExpr::BinOp {
                                op: BinOp::IAdd,
                                lhs: il,
                                rhs: ir,
                                ..
                            },
                            IrExpr::IntConst(c2),
                        ) => {
                            if let IrExpr::IntConst(c1) = ir.as_ref() {
                                Some(IrExpr::BinOp {
                                    op: BinOp::IAdd,
                                    lhs: il.clone(),
                                    rhs: Box::new(IrExpr::IntConst(c1.wrapping_add(*c2))),
                                    ty: ty.clone(),
                                })
                            } else {
                                None
                            }
                        }
                        (
                            BinOp::IAdd,
                            IrExpr::BinOp {
                                op: BinOp::ISub,
                                lhs: il,
                                rhs: ir,
                                ..
                            },
                            IrExpr::IntConst(c2),
                        ) => {
                            if let IrExpr::IntConst(c1) = ir.as_ref() {
                                Some(IrExpr::BinOp {
                                    op: BinOp::IAdd,
                                    lhs: il.clone(),
                                    rhs: Box::new(IrExpr::IntConst(c2.wrapping_sub(*c1))),
                                    ty: ty.clone(),
                                })
                            } else {
                                None
                            }
                        }
                        (
                            BinOp::ISub,
                            IrExpr::BinOp {
                                op: BinOp::IAdd,
                                lhs: il,
                                rhs: ir,
                                ..
                            },
                            IrExpr::IntConst(c2),
                        ) => {
                            if let IrExpr::IntConst(c1) = ir.as_ref() {
                                Some(IrExpr::BinOp {
                                    op: BinOp::IAdd,
                                    lhs: il.clone(),
                                    rhs: Box::new(IrExpr::IntConst(c1.wrapping_sub(*c2))),
                                    ty: ty.clone(),
                                })
                            } else {
                                None
                            }
                        }
                        (
                            BinOp::ISub,
                            IrExpr::BinOp {
                                op: BinOp::ISub,
                                lhs: il,
                                rhs: ir,
                                ..
                            },
                            IrExpr::IntConst(c2),
                        ) => {
                            if let IrExpr::IntConst(c1) = ir.as_ref() {
                                Some(IrExpr::BinOp {
                                    op: BinOp::ISub,
                                    lhs: il.clone(),
                                    rhs: Box::new(IrExpr::IntConst(c1.wrapping_add(*c2))),
                                    ty: ty.clone(),
                                })
                            } else {
                                None
                            }
                        }
                        (
                            BinOp::IAdd,
                            _,
                            IrExpr::BinOp {
                                op: BinOp::ISub,
                                lhs: il,
                                rhs: ir,
                                ..
                            },
                        ) => {
                            if let IrExpr::UnOp {
                                op: UnOp::INeg,
                                operand,
                                ..
                            } = il.as_ref()
                            {
                                Some(IrExpr::BinOp {
                                    op: BinOp::ISub,
                                    lhs: Box::new(IrExpr::BinOp {
                                        op: BinOp::ISub,
                                        lhs: lhs.clone(),
                                        rhs: operand.clone(),
                                        ty: ty.clone(),
                                    }),
                                    rhs: ir.clone(),
                                    ty: ty.clone(),
                                })
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                }

                // g) Associative constant-factor flattening for IMul / LMul trees
                //    (e.g. `(a * 448800547) * (1068908683 * b) * -947181387` -> `(a * b) * -947181387`).
                if !step && replacement.is_none() {
                    if *op == BinOp::IMul {
                        replacement = flatten_mul_consts_i32(lhs, rhs, ty);
                    } else if *op == BinOp::LMul {
                        replacement = flatten_mul_consts_i64(lhs, rhs, ty);
                    }
                }

                // h) Distributive inverse cancellation: `(x * D +/- y) * E` -> `x +/- (y * E)`
                //    when `D * E == +/-1` and distributing strictly reduces `IMul`/`LMul` count.
                if !step && replacement.is_none() {
                    if *op == BinOp::IMul {
                        replacement = distribute_mul_inverse_i32(lhs, rhs, ty);
                    } else if *op == BinOp::LMul {
                        replacement = distribute_mul_inverse_i64(lhs, rhs, ty);
                    }
                }

                // i) Multi-term constant folding & leading-negative cleanup for IAdd/ISub & LAdd/LSub
                //    (e.g. `20 + x - (-1)` -> `x + 21`, `(-1) + var12 - X` -> `var12 - X - 1`).
                if !step && replacement.is_none() {
                    if matches!(*op, BinOp::IAdd | BinOp::ISub) {
                        replacement = flatten_add_consts_i32(*op, lhs, rhs, ty);
                    } else if matches!(*op, BinOp::LAdd | BinOp::LSub) {
                        replacement = flatten_add_consts_i64(*op, lhs, rhs, ty);
                    }
                }
            }
            _ => {}
        }
        if let Some(rep) = replacement {
            *e = rep;
            step = true;
        }
        if !step {
            break;
        }
        changed = true;
    }

    changed
}

fn flatten_mul_consts_i32(lhs: &IrExpr, rhs: &IrExpr, ty: &IrType) -> Option<IrExpr> {
    use crate::types::{BinOp, UnOp};
    fn collect(
        e: &IrExpr,
        factors: &mut Vec<IrExpr>,
        acc: &mut i32,
        consts: &mut usize,
        negs: &mut usize,
    ) {
        match e {
            IrExpr::IntConst(c) => {
                *acc = acc.wrapping_mul(*c);
                *consts += 1;
            }
            IrExpr::BinOp {
                op: BinOp::IMul,
                lhs,
                rhs,
                ..
            } => {
                collect(lhs, factors, acc, consts, negs);
                collect(rhs, factors, acc, consts, negs);
            }
            IrExpr::UnOp {
                op: UnOp::INeg,
                operand,
                ..
            } => {
                *acc = acc.wrapping_neg();
                *negs += 1;
                collect(operand, factors, acc, consts, negs);
            }
            _ => factors.push(e.clone()),
        }
    }
    let mut factors = Vec::new();
    let mut acc: i32 = 1;
    let mut consts = 0usize;
    let mut negs = 0usize;
    collect(lhs, &mut factors, &mut acc, &mut consts, &mut negs);
    collect(rhs, &mut factors, &mut acc, &mut consts, &mut negs);

    let simplifies = consts >= 2
        || negs >= 2
        || (negs >= 1 && consts >= 1)
        || (consts == 1 && matches!(acc, 0 | 1 | -1));
    if !simplifies {
        return None;
    }
    if factors.is_empty() {
        return Some(IrExpr::IntConst(acc));
    }
    if acc == 0 && factors.iter().all(|f| !expr_has_side_effect(f)) {
        return Some(IrExpr::IntConst(0));
    }
    if acc == 0 {
        return None;
    }
    let mut iter = factors.into_iter();
    let mut prod = iter.next().unwrap();
    for f in iter {
        prod = IrExpr::BinOp {
            op: BinOp::IMul,
            lhs: Box::new(prod),
            rhs: Box::new(f),
            ty: ty.clone(),
        };
    }
    if acc == 1 {
        Some(prod)
    } else if acc == -1 {
        Some(IrExpr::UnOp {
            op: UnOp::INeg,
            operand: Box::new(prod),
            ty: ty.clone(),
        })
    } else {
        Some(IrExpr::BinOp {
            op: BinOp::IMul,
            lhs: Box::new(prod),
            rhs: Box::new(IrExpr::IntConst(acc)),
            ty: ty.clone(),
        })
    }
}

fn flatten_mul_consts_i64(lhs: &IrExpr, rhs: &IrExpr, ty: &IrType) -> Option<IrExpr> {
    use crate::types::{BinOp, UnOp};
    fn collect(
        e: &IrExpr,
        factors: &mut Vec<IrExpr>,
        acc: &mut i64,
        consts: &mut usize,
        negs: &mut usize,
    ) {
        match e {
            IrExpr::LongConst(c) => {
                *acc = acc.wrapping_mul(*c);
                *consts += 1;
            }
            IrExpr::BinOp {
                op: BinOp::LMul,
                lhs,
                rhs,
                ..
            } => {
                collect(lhs, factors, acc, consts, negs);
                collect(rhs, factors, acc, consts, negs);
            }
            IrExpr::UnOp {
                op: UnOp::LNeg,
                operand,
                ..
            } => {
                *acc = acc.wrapping_neg();
                *negs += 1;
                collect(operand, factors, acc, consts, negs);
            }
            _ => factors.push(e.clone()),
        }
    }
    let mut factors = Vec::new();
    let mut acc: i64 = 1;
    let mut consts = 0usize;
    let mut negs = 0usize;
    collect(lhs, &mut factors, &mut acc, &mut consts, &mut negs);
    collect(rhs, &mut factors, &mut acc, &mut consts, &mut negs);

    let simplifies = consts >= 2
        || negs >= 2
        || (negs >= 1 && consts >= 1)
        || (consts == 1 && matches!(acc, 0 | 1 | -1));
    if !simplifies {
        return None;
    }
    if factors.is_empty() {
        return Some(IrExpr::LongConst(acc));
    }
    if acc == 0 && factors.iter().all(|f| !expr_has_side_effect(f)) {
        return Some(IrExpr::LongConst(0));
    }
    if acc == 0 {
        return None;
    }
    let mut iter = factors.into_iter();
    let mut prod = iter.next().unwrap();
    for f in iter {
        prod = IrExpr::BinOp {
            op: BinOp::LMul,
            lhs: Box::new(prod),
            rhs: Box::new(f),
            ty: ty.clone(),
        };
    }
    if acc == 1 {
        Some(prod)
    } else if acc == -1 {
        Some(IrExpr::UnOp {
            op: UnOp::LNeg,
            operand: Box::new(prod),
            ty: ty.clone(),
        })
    } else {
        Some(IrExpr::BinOp {
            op: BinOp::LMul,
            lhs: Box::new(prod),
            rhs: Box::new(IrExpr::LongConst(acc)),
            ty: ty.clone(),
        })
    }
}

fn distribute_mul_inverse_i32(lhs: &IrExpr, rhs: &IrExpr, ty: &IrType) -> Option<IrExpr> {
    use crate::types::{BinOp, UnOp};
    let (sum, factor) = match (lhs, rhs) {
        (s, IrExpr::IntConst(c)) | (IrExpr::IntConst(c), s)
            if (*c & 1) != 0 && *c != 1 && *c != -1 =>
        {
            (s, *c)
        }
        _ => return None,
    };
    let IrExpr::BinOp {
        op: sum_op @ (BinOp::IAdd | BinOp::ISub),
        lhs: sl,
        rhs: sr,
        ..
    } = sum
    else {
        return None;
    };
    fn cancels(e: &IrExpr, factor: i32, ty: &IrType) -> Option<IrExpr> {
        let IrExpr::BinOp {
            op: BinOp::IMul,
            lhs: a,
            rhs: b,
            ..
        } = e
        else {
            return None;
        };
        let (other, d) = match (a.as_ref(), b.as_ref()) {
            (x, IrExpr::IntConst(d)) | (IrExpr::IntConst(d), x) => (x, *d),
            _ => return None,
        };
        let p = factor.wrapping_mul(d);
        if p == 1 {
            Some(other.clone())
        } else if p == -1 {
            Some(IrExpr::UnOp {
                op: UnOp::INeg,
                operand: Box::new(other.clone()),
                ty: ty.clone(),
            })
        } else {
            None
        }
    }
    fn mul_delta(e: &IrExpr, factor: i32, ty: &IrType, any_cancel: &mut bool) -> isize {
        if cancels(e, factor, ty).is_some() {
            *any_cancel = true;
            -1
        } else if matches!(e, IrExpr::IntConst(_)) {
            0
        } else if let IrExpr::BinOp {
            op: BinOp::IAdd | BinOp::ISub,
            lhs,
            rhs,
            ..
        } = e
        {
            mul_delta(lhs, factor, ty, any_cancel) + mul_delta(rhs, factor, ty, any_cancel)
        } else {
            1
        }
    }
    fn mul_by(e: &IrExpr, factor: i32, ty: &IrType) -> IrExpr {
        if let Some(c) = cancels(e, factor, ty) {
            c
        } else if let IrExpr::IntConst(k) = e {
            IrExpr::IntConst(k.wrapping_mul(factor))
        } else if let IrExpr::BinOp {
            op: inner_op @ (BinOp::IAdd | BinOp::ISub),
            lhs,
            rhs,
            ty: inner_ty,
        } = e
        {
            IrExpr::BinOp {
                op: *inner_op,
                lhs: Box::new(mul_by(lhs, factor, inner_ty)),
                rhs: Box::new(mul_by(rhs, factor, inner_ty)),
                ty: inner_ty.clone(),
            }
        } else {
            IrExpr::BinOp {
                op: BinOp::IMul,
                lhs: Box::new(e.clone()),
                rhs: Box::new(IrExpr::IntConst(factor)),
                ty: ty.clone(),
            }
        }
    }
    // Replacing the outer `IMul` saves 1 multiply, so net delta is `mul_delta(sl) + mul_delta(sr) - 1`.
    // Only distribute when at least one leaf cancels and total multiplies strictly decrease.
    let mut any_cancel = false;
    let delta =
        mul_delta(sl, factor, ty, &mut any_cancel) + mul_delta(sr, factor, ty, &mut any_cancel);
    if !any_cancel || delta > 0 {
        return None;
    }
    Some(IrExpr::BinOp {
        op: *sum_op,
        lhs: Box::new(mul_by(sl, factor, ty)),
        rhs: Box::new(mul_by(sr, factor, ty)),
        ty: ty.clone(),
    })
}

fn distribute_mul_inverse_i64(lhs: &IrExpr, rhs: &IrExpr, ty: &IrType) -> Option<IrExpr> {
    use crate::types::{BinOp, UnOp};
    let (sum, factor) = match (lhs, rhs) {
        (s, IrExpr::LongConst(c)) | (IrExpr::LongConst(c), s)
            if (*c & 1) != 0 && *c != 1 && *c != -1 =>
        {
            (s, *c)
        }
        _ => return None,
    };
    let IrExpr::BinOp {
        op: sum_op @ (BinOp::LAdd | BinOp::LSub),
        lhs: sl,
        rhs: sr,
        ..
    } = sum
    else {
        return None;
    };
    fn cancels(e: &IrExpr, factor: i64, ty: &IrType) -> Option<IrExpr> {
        let IrExpr::BinOp {
            op: BinOp::LMul,
            lhs: a,
            rhs: b,
            ..
        } = e
        else {
            return None;
        };
        let (other, d) = match (a.as_ref(), b.as_ref()) {
            (x, IrExpr::LongConst(d)) | (IrExpr::LongConst(d), x) => (x, *d),
            _ => return None,
        };
        let p = factor.wrapping_mul(d);
        if p == 1 {
            Some(other.clone())
        } else if p == -1 {
            Some(IrExpr::UnOp {
                op: UnOp::LNeg,
                operand: Box::new(other.clone()),
                ty: ty.clone(),
            })
        } else {
            None
        }
    }
    fn mul_delta(e: &IrExpr, factor: i64, ty: &IrType, any_cancel: &mut bool) -> isize {
        if cancels(e, factor, ty).is_some() {
            *any_cancel = true;
            -1
        } else if matches!(e, IrExpr::LongConst(_)) {
            0
        } else if let IrExpr::BinOp {
            op: BinOp::LAdd | BinOp::LSub,
            lhs,
            rhs,
            ..
        } = e
        {
            mul_delta(lhs, factor, ty, any_cancel) + mul_delta(rhs, factor, ty, any_cancel)
        } else {
            1
        }
    }
    fn mul_by(e: &IrExpr, factor: i64, ty: &IrType) -> IrExpr {
        if let Some(c) = cancels(e, factor, ty) {
            c
        } else if let IrExpr::LongConst(k) = e {
            IrExpr::LongConst(k.wrapping_mul(factor))
        } else if let IrExpr::BinOp {
            op: inner_op @ (BinOp::LAdd | BinOp::LSub),
            lhs,
            rhs,
            ty: inner_ty,
        } = e
        {
            IrExpr::BinOp {
                op: *inner_op,
                lhs: Box::new(mul_by(lhs, factor, inner_ty)),
                rhs: Box::new(mul_by(rhs, factor, inner_ty)),
                ty: inner_ty.clone(),
            }
        } else {
            IrExpr::BinOp {
                op: BinOp::LMul,
                lhs: Box::new(e.clone()),
                rhs: Box::new(IrExpr::LongConst(factor)),
                ty: ty.clone(),
            }
        }
    }
    let mut any_cancel = false;
    let delta =
        mul_delta(sl, factor, ty, &mut any_cancel) + mul_delta(sr, factor, ty, &mut any_cancel);
    if !any_cancel || delta > 0 {
        return None;
    }
    Some(IrExpr::BinOp {
        op: *sum_op,
        lhs: Box::new(mul_by(sl, factor, ty)),
        rhs: Box::new(mul_by(sr, factor, ty)),
        ty: ty.clone(),
    })
}

fn flatten_add_consts_i32(
    root_op: crate::types::BinOp,
    lhs: &IrExpr,
    rhs: &IrExpr,
    ty: &IrType,
) -> Option<IrExpr> {
    use crate::types::{BinOp, UnOp};
    fn collect(
        e: &IrExpr,
        neg: bool,
        terms: &mut Vec<(bool, IrExpr)>,
        const_sum: &mut i32,
        consts: &mut usize,
        leading_neg_const: &mut bool,
    ) {
        match e {
            IrExpr::IntConst(c) => {
                let v = if neg { c.wrapping_neg() } else { *c };
                if terms.is_empty() && *consts == 0 && v < 0 {
                    *leading_neg_const = true;
                }
                *const_sum = const_sum.wrapping_add(v);
                *consts += 1;
            }
            IrExpr::BinOp {
                op: BinOp::IAdd,
                lhs,
                rhs,
                ..
            } => {
                collect(lhs, neg, terms, const_sum, consts, leading_neg_const);
                collect(rhs, neg, terms, const_sum, consts, leading_neg_const);
            }
            IrExpr::BinOp {
                op: BinOp::ISub,
                lhs,
                rhs,
                ..
            } => {
                collect(lhs, neg, terms, const_sum, consts, leading_neg_const);
                collect(rhs, !neg, terms, const_sum, consts, leading_neg_const);
            }
            IrExpr::UnOp {
                op: UnOp::INeg,
                operand,
                ..
            } => {
                collect(operand, !neg, terms, const_sum, consts, leading_neg_const);
            }
            _ => terms.push((neg, e.clone())),
        }
    }
    let mut terms = Vec::new();
    let mut const_sum: i32 = 0;
    let mut consts = 0usize;
    let mut leading_neg_const = false;
    collect(
        lhs,
        false,
        &mut terms,
        &mut const_sum,
        &mut consts,
        &mut leading_neg_const,
    );
    collect(
        rhs,
        root_op == BinOp::ISub,
        &mut terms,
        &mut const_sum,
        &mut consts,
        &mut leading_neg_const,
    );

    // Check if we can pull a pure positive term ahead of a leading negated term (e.g. `-X + var12` -> `var12 - X`).
    let movable_pos_idx = if terms.first().is_some_and(|(neg, _)| *neg) {
        terms
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(idx, (neg, ex))| {
                if *neg {
                    return None;
                }
                let is_local = matches!(ex, IrExpr::Local(..) | IrExpr::Temp(..));
                let all_pure = terms[..=idx].iter().all(|(_, t)| !expr_has_side_effect(t));
                (is_local || all_pure).then_some(idx)
            })
    } else {
        None
    };

    let simplifies = consts >= 2
        || (consts == 1 && const_sum == 0)
        || (leading_neg_const && !terms.is_empty())
        || movable_pos_idx.is_some();
    if !simplifies {
        return None;
    }

    if let Some(idx) = movable_pos_idx {
        let pos = terms.remove(idx);
        terms.insert(0, pos);
    }

    if terms.is_empty() {
        return Some(IrExpr::IntConst(const_sum));
    }

    let mut iter = terms.into_iter();
    let (first_neg, first_expr) = iter.next().unwrap();
    let mut acc = if first_neg {
        IrExpr::UnOp {
            op: UnOp::INeg,
            operand: Box::new(first_expr),
            ty: ty.clone(),
        }
    } else {
        first_expr
    };
    for (neg, t) in iter {
        acc = IrExpr::BinOp {
            op: if neg { BinOp::ISub } else { BinOp::IAdd },
            lhs: Box::new(acc),
            rhs: Box::new(t),
            ty: ty.clone(),
        };
    }
    if const_sum > 0 {
        acc = IrExpr::BinOp {
            op: BinOp::IAdd,
            lhs: Box::new(acc),
            rhs: Box::new(IrExpr::IntConst(const_sum)),
            ty: ty.clone(),
        };
    } else if const_sum < 0 && const_sum != i32::MIN {
        acc = IrExpr::BinOp {
            op: BinOp::ISub,
            lhs: Box::new(acc),
            rhs: Box::new(IrExpr::IntConst(-const_sum)),
            ty: ty.clone(),
        };
    } else if const_sum == i32::MIN {
        acc = IrExpr::BinOp {
            op: BinOp::IAdd,
            lhs: Box::new(acc),
            rhs: Box::new(IrExpr::IntConst(i32::MIN)),
            ty: ty.clone(),
        };
    }
    Some(acc)
}

fn flatten_add_consts_i64(
    root_op: crate::types::BinOp,
    lhs: &IrExpr,
    rhs: &IrExpr,
    ty: &IrType,
) -> Option<IrExpr> {
    use crate::types::{BinOp, UnOp};
    fn collect(
        e: &IrExpr,
        neg: bool,
        terms: &mut Vec<(bool, IrExpr)>,
        const_sum: &mut i64,
        consts: &mut usize,
        leading_neg_const: &mut bool,
    ) {
        match e {
            IrExpr::LongConst(c) => {
                let v = if neg { c.wrapping_neg() } else { *c };
                if terms.is_empty() && *consts == 0 && v < 0 {
                    *leading_neg_const = true;
                }
                *const_sum = const_sum.wrapping_add(v);
                *consts += 1;
            }
            IrExpr::BinOp {
                op: BinOp::LAdd,
                lhs,
                rhs,
                ..
            } => {
                collect(lhs, neg, terms, const_sum, consts, leading_neg_const);
                collect(rhs, neg, terms, const_sum, consts, leading_neg_const);
            }
            IrExpr::BinOp {
                op: BinOp::LSub,
                lhs,
                rhs,
                ..
            } => {
                collect(lhs, neg, terms, const_sum, consts, leading_neg_const);
                collect(rhs, !neg, terms, const_sum, consts, leading_neg_const);
            }
            IrExpr::UnOp {
                op: UnOp::LNeg,
                operand,
                ..
            } => {
                collect(operand, !neg, terms, const_sum, consts, leading_neg_const);
            }
            _ => terms.push((neg, e.clone())),
        }
    }
    let mut terms = Vec::new();
    let mut const_sum: i64 = 0;
    let mut consts = 0usize;
    let mut leading_neg_const = false;
    collect(
        lhs,
        false,
        &mut terms,
        &mut const_sum,
        &mut consts,
        &mut leading_neg_const,
    );
    collect(
        rhs,
        root_op == BinOp::LSub,
        &mut terms,
        &mut const_sum,
        &mut consts,
        &mut leading_neg_const,
    );

    let movable_pos_idx = if terms.first().is_some_and(|(neg, _)| *neg) {
        terms
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(idx, (neg, ex))| {
                if *neg {
                    return None;
                }
                let is_local = matches!(ex, IrExpr::Local(..) | IrExpr::Temp(..));
                let all_pure = terms[..=idx].iter().all(|(_, t)| !expr_has_side_effect(t));
                (is_local || all_pure).then_some(idx)
            })
    } else {
        None
    };

    let simplifies = consts >= 2
        || (consts == 1 && const_sum == 0)
        || (leading_neg_const && !terms.is_empty())
        || movable_pos_idx.is_some();
    if !simplifies {
        return None;
    }

    if let Some(idx) = movable_pos_idx {
        let pos = terms.remove(idx);
        terms.insert(0, pos);
    }

    if terms.is_empty() {
        return Some(IrExpr::LongConst(const_sum));
    }

    let mut iter = terms.into_iter();
    let (first_neg, first_expr) = iter.next().unwrap();
    let mut acc = if first_neg {
        IrExpr::UnOp {
            op: UnOp::LNeg,
            operand: Box::new(first_expr),
            ty: ty.clone(),
        }
    } else {
        first_expr
    };
    for (neg, t) in iter {
        acc = IrExpr::BinOp {
            op: if neg { BinOp::LSub } else { BinOp::LAdd },
            lhs: Box::new(acc),
            rhs: Box::new(t),
            ty: ty.clone(),
        };
    }
    if const_sum > 0 {
        acc = IrExpr::BinOp {
            op: BinOp::LAdd,
            lhs: Box::new(acc),
            rhs: Box::new(IrExpr::LongConst(const_sum)),
            ty: ty.clone(),
        };
    } else if const_sum < 0 && const_sum != i64::MIN {
        acc = IrExpr::BinOp {
            op: BinOp::LSub,
            lhs: Box::new(acc),
            rhs: Box::new(IrExpr::LongConst(-const_sum)),
            ty: ty.clone(),
        };
    } else if const_sum == i64::MIN {
        acc = IrExpr::BinOp {
            op: BinOp::LAdd,
            lhs: Box::new(acc),
            rhs: Box::new(IrExpr::LongConst(i64::MIN)),
            ty: ty.clone(),
        };
    }
    Some(acc)
}

fn simplify_int_cond(c: &mut IrCondition) -> bool {
    use crate::types::BinOp;
    let mut changed = false;

    match c {
        IrCondition::IntCmp { op, lhs, rhs } => {
            changed |= simplify_int_expr(lhs);
            changed |= simplify_int_expr(rhs);

            // 1. Unwrap int bitwise-NOT (`^ -1`) comparisons:
            //    `~a op ~b` <=> `a flip(op) b`
            //    `~a op C`  <=> `a flip(op) ~C`
            //    `C op ~b`  <=> `~C flip(op) b`
            loop {
                let mut step = false;
                if let (Some(a), Some(b)) = (extract_int_not(lhs), extract_int_not(rhs)) {
                    let na = a.clone();
                    let nb = b.clone();
                    *op = flip_cmp(*op);
                    *lhs = na;
                    *rhs = nb;
                    step = true;
                } else if let (Some(a), IrExpr::IntConst(cv)) = (extract_int_not(lhs), &*rhs) {
                    let na = a.clone();
                    let ncv = !*cv;
                    *op = flip_cmp(*op);
                    *lhs = na;
                    *rhs = IrExpr::IntConst(ncv);
                    step = true;
                } else if let (IrExpr::IntConst(cv), Some(b)) = (&*lhs, extract_int_not(rhs)) {
                    let nb = b.clone();
                    let ncv = !*cv;
                    *op = flip_cmp(*op);
                    *lhs = IrExpr::IntConst(ncv);
                    *rhs = nb;
                    step = true;
                }
                // 2. Unwrap long bitwise-NOT (`^ -1L`) inside `LCmp(a, b) op 0`
                else if matches!(&*rhs, IrExpr::IntConst(0))
                    && let IrExpr::BinOp {
                        op: BinOp::LCmp,
                        lhs: la,
                        rhs: lb,
                        ..
                    } = lhs
                {
                    if let (Some(a), Some(b)) = (extract_long_not(la), extract_long_not(lb)) {
                        let na = a.clone();
                        let nb = b.clone();
                        *op = flip_cmp(*op);
                        **la = na;
                        **lb = nb;
                        step = true;
                    } else if let (Some(a), IrExpr::LongConst(cv)) =
                        (extract_long_not(la), lb.as_ref())
                    {
                        let na = a.clone();
                        let ncv = !*cv;
                        *op = flip_cmp(*op);
                        **la = na;
                        **lb = IrExpr::LongConst(ncv);
                        step = true;
                    } else if let (IrExpr::LongConst(cv), Some(b)) =
                        (la.as_ref(), extract_long_not(lb))
                    {
                        let nb = b.clone();
                        let ncv = !*cv;
                        *op = flip_cmp(*op);
                        **la = IrExpr::LongConst(ncv);
                        **lb = nb;
                        step = true;
                    }
                } else if matches!(&*lhs, IrExpr::IntConst(0))
                    && let IrExpr::BinOp {
                        op: BinOp::LCmp,
                        lhs: la,
                        rhs: lb,
                        ..
                    } = rhs
                {
                    if let (Some(a), Some(b)) = (extract_long_not(la), extract_long_not(lb)) {
                        let na = a.clone();
                        let nb = b.clone();
                        *op = flip_cmp(*op);
                        **la = na;
                        **lb = nb;
                        step = true;
                    } else if let (Some(a), IrExpr::LongConst(cv)) =
                        (extract_long_not(la), lb.as_ref())
                    {
                        let na = a.clone();
                        let ncv = !*cv;
                        *op = flip_cmp(*op);
                        **la = na;
                        **lb = IrExpr::LongConst(ncv);
                        step = true;
                    } else if let (IrExpr::LongConst(cv), Some(b)) =
                        (la.as_ref(), extract_long_not(lb))
                    {
                        let nb = b.clone();
                        let ncv = !*cv;
                        *op = flip_cmp(*op);
                        **la = IrExpr::LongConst(ncv);
                        **lb = nb;
                        step = true;
                    }
                }
                if !step {
                    break;
                }
                changed = true;
            }
        }
        IrCondition::RefCmp { lhs, rhs, .. } => {
            changed |= simplify_int_expr(lhs);
            changed |= simplify_int_expr(rhs);
        }
        IrCondition::IsNull { expr, .. } => {
            changed |= simplify_int_expr(expr);
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            changed |= simplify_int_cond(a);
            changed |= simplify_int_cond(b);
        }
    }
    changed |= comparisons::put_literal_on_right(c);
    changed
}

fn simplify_int_stmt(s: &mut IrStmt) -> bool {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => simplify_int_expr(value),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => simplify_int_expr(array) | simplify_int_expr(index) | simplify_int_expr(value),
        IrStmt::PutField {
            receiver, value, ..
        } => simplify_int_expr(receiver) | simplify_int_expr(value),
    }
}

fn simplify_int_term(t: &mut IrTerminator) -> bool {
    match t {
        IrTerminator::CondBranch { cond, .. } => simplify_int_cond(cond),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => simplify_int_expr(expr),
        _ => false,
    }
}

struct JagStringDecoder {
    key: MethodKey,
    str_param_idx: usize,
    bytes_local: LocalVar,
    obj_local: LocalVar,
    ret_cls: String,
    get_bytes_expr: IrExpr,
    new_obj_expr: IrExpr,
    bytes_field: lazarus_classfile::MemberRef,
    len_field: lazarus_classfile::MemberRef,
    lo: i32,
    hi: i32,
    base: i32,
    off: i32,
    skip_nul: bool,
    exit_stmts: Vec<IrStmt>,
    exit_term: IrTerminator,
}

/// Decodes Jagex's `JagString` ASCII-escape literal encoding (used in 4xx–530 clients, where
/// prefix bytes in `[lo..=hi]` encode `(b1 - lo) * base + (b2 - off)` to keep non-ASCII Windows-1252
/// characters and punctuation 7-bit ASCII in `.class` constant pools).
///
/// When every call site of a detected decoder method passes a constant string literal, rewrites
/// every call site to the clean decoded string and simplifies the decoder body to copy the Latin-1
/// bytes directly (`obj.bytes = arg.getBytes(); obj.len = bytes.length;`), preserving exact
/// byte-for-byte runtime semantics.
pub fn decode_jagstring_literals(classes: &[ClassFile], lifted_by_class: &mut [Vec<IrMethod>]) {
    let internal_classes: HashSet<&str> = classes.iter().map(|c| c.this_class.as_str()).collect();
    let mut candidates: HashMap<MethodKey, JagStringDecoder> = HashMap::new();

    for (cf, irs) in classes.iter().zip(lifted_by_class.iter()) {
        for ir in irs {
            if let Some(dec) = detect_jagstring_decoder(cf, ir, &internal_classes) {
                candidates.insert(dec.key.clone(), dec);
            }
        }
    }
    if candidates.is_empty() {
        return;
    }

    // Verify every single call site of each candidate passes a StringConst at `str_param_idx`.
    let mut call_counts: HashMap<MethodKey, usize> = HashMap::new();
    let mut disqualified: HashSet<MethodKey> = HashSet::new();
    for irs in lifted_by_class.iter() {
        for ir in irs {
            for b in &ir.blocks {
                for s in &b.stmts {
                    check_jagstring_calls_stmt(s, &candidates, &mut call_counts, &mut disqualified);
                }
                check_jagstring_calls_term(
                    &b.terminator,
                    &candidates,
                    &mut call_counts,
                    &mut disqualified,
                );
            }
        }
    }

    candidates
        .retain(|k, _| !disqualified.contains(k) && call_counts.get(k).copied().unwrap_or(0) > 0);
    if candidates.is_empty() {
        return;
    }

    // 1. Decode all call-site string literals
    for irs in lifted_by_class.iter_mut() {
        for ir in irs.iter_mut() {
            for b in &mut ir.blocks {
                for s in &mut b.stmts {
                    rewrite_jagstring_calls_stmt(s, &candidates);
                }
                rewrite_jagstring_calls_term(&mut b.terminator, &candidates);
            }
        }
    }

    // 2. Simplify each decoder method body to copy the decoded bytes directly
    for (cf, irs) in classes.iter().zip(lifted_by_class.iter_mut()) {
        for ir in irs.iter_mut() {
            let mk = (
                cf.this_class.clone(),
                ir.method_name.clone(),
                ir.descriptor.clone(),
            );
            let Some(dec) = candidates.get(&mk) else {
                continue;
            };
            let bytes_ty = IrType::Array(Box::new(crate::types::ArrayElemType::Byte));
            let obj_ty = IrType::Ref(dec.ret_cls.clone());
            let mut stmts = vec![
                IrStmt::AssignLocal {
                    dst: dec.bytes_local,
                    value: dec.get_bytes_expr.clone(),
                },
                IrStmt::AssignLocal {
                    dst: dec.obj_local,
                    value: dec.new_obj_expr.clone(),
                },
                IrStmt::PutField {
                    field: dec.bytes_field.clone(),
                    receiver: IrExpr::Local(dec.obj_local, obj_ty.clone()),
                    value: IrExpr::Local(dec.bytes_local, bytes_ty.clone()),
                },
                IrStmt::PutField {
                    field: dec.len_field.clone(),
                    receiver: IrExpr::Local(dec.obj_local, obj_ty),
                    value: IrExpr::ArrayLength(Box::new(IrExpr::Local(dec.bytes_local, bytes_ty))),
                },
            ];
            stmts.extend(dec.exit_stmts.iter().cloned());
            ir.blocks = vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts,
                terminator: dec.exit_term.clone(),
                exception_edges: Vec::new(),
                is_handler_entry: false,
                handler_catch_type: None,
            }];
            prune_unused_declarations(ir);
        }
    }
}

fn decode_jagstring_bytes(
    raw: &str,
    lo: i32,
    hi: i32,
    base: i32,
    off: i32,
    skip_nul: bool,
) -> String {
    let bytes: Vec<u8> = raw.chars().map(|c| (c as u32 & 0xff) as u8).collect();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i] as i32;
        i += 1;
        if b >= lo && b <= hi {
            if i < bytes.len() {
                let b2 = bytes[i] as i32;
                i += 1;
                let decoded = ((b - lo).wrapping_mul(base).wrapping_add(b2 - off) & 0xff) as u8;
                out.push(decoded);
            } else {
                break;
            }
        } else if !skip_nul || b != 0 {
            out.push(b as u8);
        }
    }
    out.into_iter().map(char::from).collect()
}

fn detect_jagstring_decoder(
    cf: &ClassFile,
    m: &IrMethod,
    internal_classes: &HashSet<&str>,
) -> Option<JagStringDecoder> {
    if !m.is_static || m.method_name == "<clinit>" || m.blocks.is_empty() {
        return None;
    }
    let IrType::Ref(ret_cls) = IrType::from_return_type(&m.return_type) else {
        return None;
    };
    if !internal_classes.contains(ret_cls.as_str()) {
        return None;
    }

    // Must take exactly one String parameter and only Int for any remaining parameters
    let mut str_param: Option<(usize, LocalVar)> = None;
    for (idx, p) in m.params.iter().enumerate() {
        match &p.ir_type {
            IrType::Ref(c) if c == "java/lang/String" => {
                if str_param.is_some() {
                    return None;
                }
                str_param = Some((
                    idx,
                    LocalVar {
                        slot: p.slot,
                        bucket: p.ir_type.bucket(),
                    },
                ));
            }
            IrType::Int => {}
            _ => return None,
        }
    }
    let (str_param_idx, str_param_lv) = str_param?;

    // Reject if any block writes static fields or throws directly
    let mut exit_block_idx: Option<usize> = None;
    for (bi, b) in m.blocks.iter().enumerate() {
        for s in &b.stmts {
            if matches!(s, IrStmt::PutStatic { .. }) {
                return None;
            }
        }
        match &b.terminator {
            IrTerminator::Return(Some(_)) => {
                if exit_block_idx.is_some() {
                    return None;
                }
                exit_block_idx = Some(bi);
            }
            IrTerminator::Throw(_) | IrTerminator::Return(None) => return None,
            _ => {}
        }
    }
    let exit_block = &m.blocks[exit_block_idx?];

    // Inspect entry block for `bytes = arg.getBytes()`, `obj = new RetCls()`, `obj.bytes = new byte[len]`
    let entry = &m.blocks[0];
    let mut bytes_local: Option<(LocalVar, IrExpr)> = None;
    let mut obj_local: Option<(LocalVar, IrExpr)> = None;
    let mut bytes_field: Option<lazarus_classfile::MemberRef> = None;
    for s in &entry.stmts {
        match s {
            IrStmt::AssignLocal { dst, value } => {
                if let IrExpr::Invoke {
                    kind: InvokeKind::Virtual,
                    method,
                    receiver: Some(recv),
                    args,
                    ..
                } = value
                    && method.owner == "java/lang/String"
                    && method.name == "getBytes"
                    && method.descriptor == "()[B"
                    && args.is_empty()
                    && matches!(recv.as_ref(), IrExpr::Local(lv, _) if *lv == str_param_lv)
                {
                    bytes_local = Some((*dst, value.clone()));
                } else if let IrExpr::NewObject {
                    class,
                    ctor_desc,
                    args,
                } = value
                    && class == &ret_cls
                    && ctor_desc == "()V"
                    && args.is_empty()
                {
                    obj_local = Some((*dst, value.clone()));
                }
            }
            IrStmt::PutField {
                field,
                receiver,
                value,
            } => {
                if let Some((obj_lv, _)) = &obj_local
                    && matches!(receiver, IrExpr::Local(lv, _) if lv == obj_lv)
                    && field.owner == ret_cls
                    && field.descriptor == "[B"
                    && matches!(
                        value,
                        IrExpr::NewArray {
                            elem: crate::types::ArrayElemType::Byte,
                            ..
                        }
                    )
                {
                    bytes_field = Some(field.clone());
                }
            }
            _ => {}
        }
    }
    let (bytes_local, get_bytes_expr) = bytes_local?;
    let (obj_local, new_obj_expr) = obj_local?;
    let bytes_field = bytes_field?;

    // Find the escape-decoding `ArrayStore`: `(byte)(b1 * base + b2 + const_sum)`
    let mut formula: Option<(LocalVar, i32, LocalVar, i32, Option<i32>)> = None;
    let mut has_unescaped_store = false;
    let mut len_field: Option<lazarus_classfile::MemberRef> = None;

    for b in &m.blocks {
        for s in &b.stmts {
            match s {
                IrStmt::ArrayStore {
                    elem: crate::types::ArrayElemType::Byte,
                    value,
                    ..
                } => {
                    if let Some(f) = extract_jagstring_escape_formula(value) {
                        formula = Some(f);
                    }
                }
                IrStmt::PutField { field, value, .. } => {
                    if field.owner == ret_cls
                        && field.descriptor == "I"
                        && matches!(
                            value,
                            IrExpr::BinOp {
                                op: crate::types::BinOp::IAdd,
                                lhs,
                                rhs,
                                ..
                            } if matches!(lhs.as_ref(), IrExpr::IntConst(1))
                                || matches!(rhs.as_ref(), IrExpr::IntConst(1))
                        )
                    {
                        len_field = Some(field.clone());
                    }
                }
                _ => {}
            }
        }
    }

    let (b1_lv, base, b2_lv, const_sum, hint_lo) = formula?;
    if b1_lv == b2_lv {
        return None;
    }
    let len_field = len_field?;

    // Verify unescaped byte store of `b1_lv`
    for b in &m.blocks {
        for s in &b.stmts {
            if let IrStmt::ArrayStore {
                elem: crate::types::ArrayElemType::Byte,
                value,
                ..
            } = s
            {
                let inner = match value {
                    IrExpr::UnOp {
                        op: crate::types::UnOp::I2B,
                        operand,
                        ..
                    } => operand.as_ref(),
                    other => other,
                };
                if matches!(inner, IrExpr::Local(lv, _) if *lv == b1_lv) {
                    has_unescaped_store = true;
                }
            }
        }
    }
    if !has_unescaped_store {
        return None;
    }

    // Extract range bounds (`lo..=hi`) and `skip_nul` check on `b1_lv`
    let mut bounds: Vec<(bool, i32)> = Vec::new();
    let mut skip_nul = false;
    for b in &m.blocks {
        if let IrTerminator::CondBranch { cond, .. } = &b.terminator {
            inspect_jagstring_bounds_cond(cond, b1_lv, &mut bounds, &mut skip_nul);
        }
    }
    bounds.sort_by_key(|&(_, c)| c);
    bounds.dedup();
    if bounds.len() < 2 {
        return None;
    }
    let (lo_ge_lt, lo_raw) = bounds[0];
    let (hi_ge_lt, hi_raw) = *bounds.last()?;
    let lo = if lo_ge_lt { lo_raw } else { lo_raw + 1 };
    let hi = if hi_ge_lt { hi_raw - 1 } else { hi_raw };
    if lo < 1 || hi < lo || hi >= 128 {
        return None;
    }
    if let Some(hlo) = hint_lo
        && hlo != lo
    {
        return None;
    }
    let off = const_sum.wrapping_add(lo.wrapping_mul(base)).wrapping_neg();
    if !(0..128).contains(&off) {
        return None;
    }

    // Verify exit block does not reference any loop-local variable (only `obj_local` or parameters)
    let param_lvs: HashSet<LocalVar> = m
        .params
        .iter()
        .map(|p| LocalVar {
            slot: p.slot,
            bucket: p.ir_type.bucket(),
        })
        .collect();
    let mut exit_locals = HashSet::new();
    for s in &exit_block.stmts {
        collect_locals_in_stmt(s, &mut exit_locals);
    }
    collect_locals_in_term(&exit_block.terminator, &mut exit_locals);
    if exit_locals
        .iter()
        .any(|lv| *lv != obj_local && !param_lvs.contains(lv))
    {
        return None;
    }

    Some(JagStringDecoder {
        key: (
            cf.this_class.clone(),
            m.method_name.clone(),
            m.descriptor.clone(),
        ),
        str_param_idx,
        bytes_local,
        obj_local,
        ret_cls,
        get_bytes_expr,
        new_obj_expr,
        bytes_field,
        len_field,
        lo,
        hi,
        base,
        off,
        skip_nul,
        exit_stmts: exit_block.stmts.clone(),
        exit_term: exit_block.terminator.clone(),
    })
}

fn extract_local_minus_const(e: &IrExpr) -> Option<(LocalVar, i32)> {
    match e {
        IrExpr::BinOp {
            op: crate::types::BinOp::ISub,
            lhs,
            rhs,
            ..
        } => {
            if let (IrExpr::Local(lv, _), IrExpr::IntConst(c)) = (lhs.as_ref(), rhs.as_ref()) {
                return Some((*lv, *c));
            }
            None
        }
        IrExpr::BinOp {
            op: crate::types::BinOp::IAdd,
            lhs,
            rhs,
            ..
        } => match (lhs.as_ref(), rhs.as_ref()) {
            (IrExpr::Local(lv, _), IrExpr::IntConst(c))
            | (IrExpr::IntConst(c), IrExpr::Local(lv, _)) => Some((*lv, c.wrapping_neg())),
            _ => None,
        },
        _ => None,
    }
}

fn extract_mul_b1_term(e: &IrExpr) -> Option<(LocalVar, i32, Option<i32>)> {
    let IrExpr::BinOp {
        op: crate::types::BinOp::IMul,
        lhs: ml,
        rhs: mr,
        ..
    } = e
    else {
        return None;
    };
    for (c_side, var_side) in [(ml.as_ref(), mr.as_ref()), (mr.as_ref(), ml.as_ref())] {
        let IrExpr::IntConst(base) = c_side else {
            continue;
        };
        if !(16..=128).contains(base) {
            continue;
        }
        if let Some((b1_lv, lo)) = extract_local_minus_const(var_side)
            && (0..128).contains(&lo)
        {
            return Some((b1_lv, *base, Some(lo)));
        }
        if let IrExpr::Local(b1_lv, _) = var_side {
            return Some((*b1_lv, *base, None));
        }
    }
    None
}

fn flatten_additive_terms<'a>(e: &'a IrExpr, sign: i32, out: &mut Vec<(i32, &'a IrExpr)>) {
    match e {
        IrExpr::BinOp {
            op: crate::types::BinOp::IAdd,
            lhs,
            rhs,
            ..
        } => {
            flatten_additive_terms(lhs, sign, out);
            flatten_additive_terms(rhs, sign, out);
        }
        IrExpr::BinOp {
            op: crate::types::BinOp::ISub,
            lhs,
            rhs,
            ..
        } => {
            flatten_additive_terms(lhs, sign, out);
            flatten_additive_terms(rhs, -sign, out);
        }
        _ => out.push((sign, e)),
    }
}

/// Extracts `(b1_lv, base, b2_lv, const_sum, hint_lo)` from any additive parenthesization or
/// distributed form of `(b1 - lo) * base + (b2 - off)`, such as:
/// - `((b1 - lo) * base) + (b2 - off)`
/// - `(b2 + (base * (b1 - lo))) - off`
/// - `((b1 - lo) * base - off) + b2`
/// - `(b1 * base) - (lo * base) + b2 - off`
/// - `(b1 * base) + b2 - (lo * base + off)`
fn extract_jagstring_escape_formula(
    e: &IrExpr,
) -> Option<(LocalVar, i32, LocalVar, i32, Option<i32>)> {
    let inner = match e {
        IrExpr::UnOp {
            op: crate::types::UnOp::I2B,
            operand,
            ..
        } => operand.as_ref(),
        other => other,
    };
    let mut terms = Vec::new();
    flatten_additive_terms(inner, 1, &mut terms);

    let mut mul_term: Option<(LocalVar, i32, Option<i32>)> = None;
    let mut b2_lv: Option<LocalVar> = None;
    let mut const_sum: i32 = 0;

    for (sign, term) in terms {
        match term {
            IrExpr::IntConst(c) => {
                const_sum = const_sum.wrapping_add(sign.wrapping_mul(*c));
            }
            IrExpr::Local(lv, _) if sign == 1 => {
                if b2_lv.is_some() {
                    return None;
                }
                b2_lv = Some(*lv);
            }
            IrExpr::BinOp {
                op: crate::types::BinOp::IMul,
                ..
            } if sign == 1 => {
                if mul_term.is_some() {
                    return None;
                }
                let (b1, base, hint_lo) = extract_mul_b1_term(term)?;
                if let Some(lo) = hint_lo {
                    const_sum = const_sum.wrapping_sub(lo.wrapping_mul(base));
                }
                mul_term = Some((b1, base, hint_lo));
            }
            _ => return None,
        }
    }

    let (b1_lv, base, hint_lo) = mul_term?;
    let b2_lv = b2_lv?;
    Some((b1_lv, base, b2_lv, const_sum, hint_lo))
}

fn inspect_jagstring_bounds_cond(
    cond: &IrCondition,
    b1_lv: LocalVar,
    bounds: &mut Vec<(bool, i32)>,
    skip_nul: &mut bool,
) {
    match cond {
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            inspect_jagstring_bounds_cond(a, b1_lv, bounds, skip_nul);
            inspect_jagstring_bounds_cond(b, b1_lv, bounds, skip_nul);
        }
        IrCondition::IntCmp { op, lhs, rhs } => {
            let (cmp_op, c) = match (lhs, rhs) {
                (IrExpr::Local(lv, _), IrExpr::IntConst(c)) if *lv == b1_lv => (*op, *c),
                (IrExpr::IntConst(c), IrExpr::Local(lv, _)) if *lv == b1_lv => (flip_cmp(*op), *c),
                _ => return,
            };
            match cmp_op {
                CmpOp::Eq | CmpOp::Ne if c == 0 => *skip_nul = true,
                CmpOp::Ge | CmpOp::Lt if (1..=128).contains(&c) => bounds.push((true, c)),
                CmpOp::Gt | CmpOp::Le if (0..128).contains(&c) => bounds.push((false, c)),
                _ => {}
            }
        }
        _ => {}
    }
}

fn collect_locals_in_expr(e: &IrExpr, out: &mut HashSet<LocalVar>) {
    match e {
        IrExpr::Local(lv, _) => {
            out.insert(*lv);
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            collect_locals_in_expr(lhs, out);
            collect_locals_in_expr(rhs, out);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => {
            collect_locals_in_expr(operand, out);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            collect_locals_in_expr(array, out);
            collect_locals_in_expr(index, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_locals_in_expr(r, out);
            }
            for a in args {
                collect_locals_in_expr(a, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_locals_in_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_locals_in_cond(cond, out);
            collect_locals_in_expr(then_expr, out);
            collect_locals_in_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_locals_in_cond(c: &IrCondition, out: &mut HashSet<LocalVar>) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_locals_in_expr(lhs, out);
            collect_locals_in_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_locals_in_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_locals_in_cond(a, out);
            collect_locals_in_cond(b, out);
        }
    }
}

fn collect_locals_in_stmt(s: &IrStmt, out: &mut HashSet<LocalVar>) {
    match s {
        IrStmt::AssignLocal { dst, value } => {
            out.insert(*dst);
            collect_locals_in_expr(value, out);
        }
        IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => collect_locals_in_expr(value, out),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_locals_in_expr(array, out);
            collect_locals_in_expr(index, out);
            collect_locals_in_expr(value, out);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_locals_in_expr(receiver, out);
            collect_locals_in_expr(value, out);
        }
    }
}

fn collect_locals_in_term(t: &IrTerminator, out: &mut HashSet<LocalVar>) {
    match t {
        IrTerminator::CondBranch { cond, .. } => collect_locals_in_cond(cond, out),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => collect_locals_in_expr(expr, out),
        _ => {}
    }
}

fn check_jagstring_calls_expr(
    e: &IrExpr,
    candidates: &HashMap<MethodKey, JagStringDecoder>,
    counts: &mut HashMap<MethodKey, usize>,
    disqualified: &mut HashSet<MethodKey>,
) {
    match e {
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if let Some(r) = receiver {
                check_jagstring_calls_expr(r, candidates, counts, disqualified);
            }
            for a in args {
                check_jagstring_calls_expr(a, candidates, counts, disqualified);
            }
            if *kind == InvokeKind::Static {
                let k = (
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                );
                if let Some(dec) = candidates.get(&k) {
                    *counts.entry(k.clone()).or_insert(0) += 1;
                    if !matches!(args.get(dec.str_param_idx), Some(IrExpr::StringConst(_))) {
                        disqualified.insert(k);
                    }
                }
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            check_jagstring_calls_expr(lhs, candidates, counts, disqualified);
            check_jagstring_calls_expr(rhs, candidates, counts, disqualified);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => {
            check_jagstring_calls_expr(operand, candidates, counts, disqualified);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            check_jagstring_calls_expr(array, candidates, counts, disqualified);
            check_jagstring_calls_expr(index, candidates, counts, disqualified);
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                check_jagstring_calls_expr(a, candidates, counts, disqualified);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            check_jagstring_calls_cond(cond, candidates, counts, disqualified);
            check_jagstring_calls_expr(then_expr, candidates, counts, disqualified);
            check_jagstring_calls_expr(else_expr, candidates, counts, disqualified);
        }
        _ => {}
    }
}

fn check_jagstring_calls_cond(
    c: &IrCondition,
    candidates: &HashMap<MethodKey, JagStringDecoder>,
    counts: &mut HashMap<MethodKey, usize>,
    disqualified: &mut HashSet<MethodKey>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            check_jagstring_calls_expr(lhs, candidates, counts, disqualified);
            check_jagstring_calls_expr(rhs, candidates, counts, disqualified);
        }
        IrCondition::IsNull { expr, .. } => {
            check_jagstring_calls_expr(expr, candidates, counts, disqualified);
        }
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            check_jagstring_calls_cond(a, candidates, counts, disqualified);
            check_jagstring_calls_cond(b, candidates, counts, disqualified);
        }
    }
}

fn check_jagstring_calls_stmt(
    s: &IrStmt,
    candidates: &HashMap<MethodKey, JagStringDecoder>,
    counts: &mut HashMap<MethodKey, usize>,
    disqualified: &mut HashSet<MethodKey>,
) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => {
            check_jagstring_calls_expr(value, candidates, counts, disqualified);
        }
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            check_jagstring_calls_expr(array, candidates, counts, disqualified);
            check_jagstring_calls_expr(index, candidates, counts, disqualified);
            check_jagstring_calls_expr(value, candidates, counts, disqualified);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            check_jagstring_calls_expr(receiver, candidates, counts, disqualified);
            check_jagstring_calls_expr(value, candidates, counts, disqualified);
        }
    }
}

fn check_jagstring_calls_term(
    t: &IrTerminator,
    candidates: &HashMap<MethodKey, JagStringDecoder>,
    counts: &mut HashMap<MethodKey, usize>,
    disqualified: &mut HashSet<MethodKey>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => {
            check_jagstring_calls_cond(cond, candidates, counts, disqualified);
        }
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => {
            check_jagstring_calls_expr(expr, candidates, counts, disqualified);
        }
        _ => {}
    }
}

fn rewrite_jagstring_calls_expr(e: &mut IrExpr, candidates: &HashMap<MethodKey, JagStringDecoder>) {
    match e {
        IrExpr::Invoke {
            kind,
            method,
            receiver,
            args,
            ..
        } => {
            if let Some(r) = receiver {
                rewrite_jagstring_calls_expr(r, candidates);
            }
            for a in args.iter_mut() {
                rewrite_jagstring_calls_expr(a, candidates);
            }
            if *kind == InvokeKind::Static {
                let k = (
                    method.owner.clone(),
                    method.name.clone(),
                    method.descriptor.clone(),
                );
                if let Some(dec) = candidates.get(&k)
                    && let Some(IrExpr::StringConst(raw)) = args.get_mut(dec.str_param_idx)
                {
                    *raw = decode_jagstring_bytes(
                        raw,
                        dec.lo,
                        dec.hi,
                        dec.base,
                        dec.off,
                        dec.skip_nul,
                    );
                }
            }
        }
        IrExpr::BinOp { lhs, rhs, .. } => {
            rewrite_jagstring_calls_expr(lhs, candidates);
            rewrite_jagstring_calls_expr(rhs, candidates);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. }
        | IrExpr::PostIncField {
            receiver: operand, ..
        } => {
            rewrite_jagstring_calls_expr(operand, candidates);
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            rewrite_jagstring_calls_expr(array, candidates);
            rewrite_jagstring_calls_expr(index, candidates);
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args.iter_mut() {
                rewrite_jagstring_calls_expr(a, candidates);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            rewrite_jagstring_calls_cond(cond, candidates);
            rewrite_jagstring_calls_expr(then_expr, candidates);
            rewrite_jagstring_calls_expr(else_expr, candidates);
        }
        _ => {}
    }
}

fn rewrite_jagstring_calls_cond(
    c: &mut IrCondition,
    candidates: &HashMap<MethodKey, JagStringDecoder>,
) {
    match c {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            rewrite_jagstring_calls_expr(lhs, candidates);
            rewrite_jagstring_calls_expr(rhs, candidates);
        }
        IrCondition::IsNull { expr, .. } => rewrite_jagstring_calls_expr(expr, candidates),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            rewrite_jagstring_calls_cond(a, candidates);
            rewrite_jagstring_calls_cond(b, candidates);
        }
    }
}

fn rewrite_jagstring_calls_stmt(s: &mut IrStmt, candidates: &HashMap<MethodKey, JagStringDecoder>) {
    match s {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => rewrite_jagstring_calls_expr(value, candidates),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            rewrite_jagstring_calls_expr(array, candidates);
            rewrite_jagstring_calls_expr(index, candidates);
            rewrite_jagstring_calls_expr(value, candidates);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            rewrite_jagstring_calls_expr(receiver, candidates);
            rewrite_jagstring_calls_expr(value, candidates);
        }
    }
}

fn rewrite_jagstring_calls_term(
    t: &mut IrTerminator,
    candidates: &HashMap<MethodKey, JagStringDecoder>,
) {
    match t {
        IrTerminator::CondBranch { cond, .. } => rewrite_jagstring_calls_cond(cond, candidates),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => rewrite_jagstring_calls_expr(expr, candidates),
        _ => {}
    }
}

/// Fold constant-index loads from provably immutable static `int[]` constant pools
/// (such as rev 691's 2,106-element `client.a` integer constant table).
///
/// Soundness invariants:
/// - The field must be an internal non-volatile `static [I` written by `PutStatic` exactly once
///   in the whole program, inside its own `<clinit>` entry block before any call/branch/side effect.
/// - Every reference to the field (direct `GetStatic` or any reaching-def local/temp/stackreg alias)
///   across the entire program must be strictly read-only (`ArrayLoad`, `ArrayLength`, null check,
///   or alias copy) -- never mutated via `ArrayStore`, passed to a call, stored in a field, or returned.
/// - Only in-bounds `IntConst` indices are folded, preserving `ArrayIndexOutOfBoundsException`
///   and dynamic-index reads intact.
pub fn fold_constant_int_arrays(
    classes: &[ClassFile],
    lifted_by_class: &mut [Vec<IrMethod>],
    hierarchy: &ClassHierarchy,
) -> usize {
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum InitVar {
        Temp(u32),
        StackReg(StackReg),
        Local(LocalVar),
    }

    fn init_var_of(e: &IrExpr) -> Option<InitVar> {
        let mut cur = e;
        while let IrExpr::CheckCast { target, expr } = cur {
            if matches!(target, IrType::Array(inner) if matches!(inner.as_ref(), crate::ArrayElemType::Int))
            {
                cur = expr.as_ref();
            } else {
                break;
            }
        }
        match cur {
            IrExpr::Temp(id, _) => Some(InitVar::Temp(*id)),
            IrExpr::StackReg(sr, _) => Some(InitVar::StackReg(*sr)),
            IrExpr::Local(lv, _) if matches!(lv.bucket, crate::TypeBucket::Ref) => {
                Some(InitVar::Local(*lv))
            }
            _ => None,
        }
    }

    fn expr_has_call_or_effect(e: &IrExpr) -> bool {
        match e {
            IrExpr::Invoke { .. }
            | IrExpr::NewObject { .. }
            | IrExpr::NewExternal { .. }
            | IrExpr::PostIncStatic { .. }
            | IrExpr::PostIncField { .. }
            | IrExpr::GetField { .. }
            | IrExpr::GetStatic { .. } => true,
            IrExpr::BinOp { lhs, rhs, .. } => {
                expr_has_call_or_effect(lhs) || expr_has_call_or_effect(rhs)
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. } => expr_has_call_or_effect(operand),
            IrExpr::ArrayLoad { array, index, .. } => {
                expr_has_call_or_effect(array) || expr_has_call_or_effect(index)
            }
            IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::StringConcat(args) => args.iter().any(expr_has_call_or_effect),
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                cond_has_call_or_effect(cond)
                    || expr_has_call_or_effect(then_expr)
                    || expr_has_call_or_effect(else_expr)
            }
            _ => false,
        }
    }

    fn cond_has_call_or_effect(c: &IrCondition) -> bool {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                expr_has_call_or_effect(lhs) || expr_has_call_or_effect(rhs)
            }
            IrCondition::IsNull { expr, .. } => expr_has_call_or_effect(expr),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                cond_has_call_or_effect(a) || cond_has_call_or_effect(b)
            }
        }
    }

    fn expr_mentions_init_var(e: &IrExpr, target: InitVar) -> bool {
        if init_var_of(e) == Some(target) {
            return true;
        }
        match e {
            IrExpr::BinOp { lhs, rhs, .. } => {
                expr_mentions_init_var(lhs, target) || expr_mentions_init_var(rhs, target)
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::GetField {
                receiver: operand, ..
            }
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. }
            | IrExpr::PostIncField {
                receiver: operand, ..
            } => expr_mentions_init_var(operand, target),
            IrExpr::ArrayLoad { array, index, .. } => {
                expr_mentions_init_var(array, target) || expr_mentions_init_var(index, target)
            }
            IrExpr::Invoke { receiver, args, .. } => {
                receiver
                    .as_deref()
                    .is_some_and(|r| expr_mentions_init_var(r, target))
                    || args.iter().any(|a| expr_mentions_init_var(a, target))
            }
            IrExpr::NewObject { args, .. }
            | IrExpr::NewExternal { args, .. }
            | IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::StringConcat(args) => args.iter().any(|a| expr_mentions_init_var(a, target)),
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                cond_mentions_init_var(cond, target)
                    || expr_mentions_init_var(then_expr, target)
                    || expr_mentions_init_var(else_expr, target)
            }
            _ => false,
        }
    }

    fn cond_mentions_init_var(c: &IrCondition, target: InitVar) -> bool {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                expr_mentions_init_var(lhs, target) || expr_mentions_init_var(rhs, target)
            }
            IrCondition::IsNull { expr, .. } => expr_mentions_init_var(expr, target),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                cond_mentions_init_var(a, target) || cond_mentions_init_var(b, target)
            }
        }
    }

    fn stmt_mentions_init_var(s: &IrStmt, target: InitVar) -> bool {
        match s {
            IrStmt::AssignLocal { value, .. }
            | IrStmt::AssignTemp { value, .. }
            | IrStmt::AssignStackReg { value, .. }
            | IrStmt::PutStatic { value, .. }
            | IrStmt::Expr(value)
            | IrStmt::MonitorEnter(value)
            | IrStmt::MonitorExit(value) => expr_mentions_init_var(value, target),
            IrStmt::ArrayStore {
                array,
                index,
                value,
                ..
            } => {
                expr_mentions_init_var(array, target)
                    || expr_mentions_init_var(index, target)
                    || expr_mentions_init_var(value, target)
            }
            IrStmt::PutField {
                receiver, value, ..
            } => expr_mentions_init_var(receiver, target) || expr_mentions_init_var(value, target),
        }
    }

    fn term_mentions_init_var(t: &IrTerminator, target: InitVar) -> bool {
        match t {
            IrTerminator::CondBranch { cond, .. } => cond_mentions_init_var(cond, target),
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => expr_mentions_init_var(expr, target),
            _ => false,
        }
    }

    // 1. Collect eligible internal non-volatile static `[I` fields.
    let mut eligible_fields: HashSet<StaticFieldKey> = HashSet::new();
    for cf in classes {
        if cf.this_class == "sign/signlink" || cf.methods.iter().any(|m| m.access_flags.is_native())
        {
            continue;
        }
        for f in &cf.fields {
            if f.descriptor == "[I"
                && f.access_flags.is_static()
                && !f
                    .access_flags
                    .has(lazarus_classfile::AccessFlags::VOLATILE_OR_BRIDGE)
            {
                eligible_fields.insert((
                    cf.this_class.clone(),
                    f.name.clone(),
                    f.descriptor.clone(),
                ));
            }
        }
    }
    if eligible_fields.is_empty() {
        return 0;
    }

    // 2. Discover constant `int[]` initializations in entry blocks of `<clinit>`.
    //    Record `(StaticFieldKey -> (table, clinit_class_idx, clinit_method_idx, put_stmt_idx))`.
    let mut candidates: HashMap<StaticFieldKey, (Vec<i32>, usize, usize, usize)> = HashMap::new();
    for (ci, class_irs) in lifted_by_class.iter().enumerate() {
        for (mi, m) in class_irs.iter().enumerate() {
            if m.method_name != "<clinit>" || m.blocks.is_empty() {
                continue;
            }
            let entry = &m.blocks[0];
            let mut active: HashMap<InitVar, (Vec<i32>, Vec<InitVar>)> = HashMap::new();
            for (si, s) in entry.stmts.iter().enumerate() {
                match s {
                    IrStmt::AssignTemp { id, value, .. } => {
                        let dst = InitVar::Temp(*id);
                        if let IrExpr::NewArray {
                            elem: crate::ArrayElemType::Int,
                            length,
                        } = value
                            && let IrExpr::IntConst(n) = length.as_ref()
                            && *n > 0
                            && *n <= 65536
                        {
                            active.insert(dst, (vec![0i32; *n as usize], vec![dst]));
                            continue;
                        }
                        if let Some(src) = init_var_of(value)
                            && let Some((tbl, mut owners)) = active.remove(&src)
                        {
                            if !owners.contains(&dst) {
                                owners.push(dst);
                            }
                            active.insert(dst, (tbl, owners));
                            continue;
                        }
                        if expr_has_call_or_effect(value) {
                            break;
                        }
                        active.retain(|&v, (_, owners)| {
                            v != dst && !owners.iter().any(|&o| expr_mentions_init_var(value, o))
                        });
                    }
                    IrStmt::AssignStackReg { reg, value, .. } => {
                        let dst = InitVar::StackReg(*reg);
                        if let IrExpr::NewArray {
                            elem: crate::ArrayElemType::Int,
                            length,
                        } = value
                            && let IrExpr::IntConst(n) = length.as_ref()
                            && *n > 0
                            && *n <= 65536
                        {
                            active.insert(dst, (vec![0i32; *n as usize], vec![dst]));
                            continue;
                        }
                        if let Some(src) = init_var_of(value)
                            && let Some((tbl, mut owners)) = active.remove(&src)
                        {
                            if !owners.contains(&dst) {
                                owners.push(dst);
                            }
                            active.insert(dst, (tbl, owners));
                            continue;
                        }
                        if expr_has_call_or_effect(value) {
                            break;
                        }
                        active.retain(|&v, (_, owners)| {
                            v != dst && !owners.iter().any(|&o| expr_mentions_init_var(value, o))
                        });
                    }
                    IrStmt::AssignLocal { dst, value } => {
                        if matches!(dst.bucket, crate::TypeBucket::Ref) {
                            let iv = InitVar::Local(*dst);
                            if let IrExpr::NewArray {
                                elem: crate::ArrayElemType::Int,
                                length,
                            } = value
                                && let IrExpr::IntConst(n) = length.as_ref()
                                && *n > 0
                                && *n <= 65536
                            {
                                active.insert(iv, (vec![0i32; *n as usize], vec![iv]));
                                continue;
                            }
                            if let Some(src) = init_var_of(value)
                                && let Some((tbl, mut owners)) = active.remove(&src)
                            {
                                if !owners.contains(&iv) {
                                    owners.push(iv);
                                }
                                active.insert(iv, (tbl, owners));
                                continue;
                            }
                            if expr_has_call_or_effect(value) {
                                break;
                            }
                            active.retain(|&v, (_, owners)| {
                                v != iv && !owners.iter().any(|&o| expr_mentions_init_var(value, o))
                            });
                        } else {
                            if expr_has_call_or_effect(value) {
                                break;
                            }
                            active.retain(|_, (_, owners)| {
                                !owners.iter().any(|&o| expr_mentions_init_var(value, o))
                            });
                        }
                    }
                    IrStmt::ArrayStore {
                        elem: crate::ArrayElemType::Int,
                        array,
                        index,
                        value,
                    } => {
                        if let Some(iv) = init_var_of(array)
                            && let Some((tbl, _)) = active.get_mut(&iv)
                            && let IrExpr::IntConst(idx) = index
                            && let IrExpr::IntConst(val) = value
                            && *idx >= 0
                            && (*idx as usize) < tbl.len()
                        {
                            tbl[*idx as usize] = *val;
                            continue;
                        }
                        if expr_has_call_or_effect(array)
                            || expr_has_call_or_effect(index)
                            || expr_has_call_or_effect(value)
                        {
                            break;
                        }
                        active.retain(|_, (_, owners)| {
                            !owners.iter().any(|&o| {
                                expr_mentions_init_var(array, o)
                                    || expr_mentions_init_var(index, o)
                                    || expr_mentions_init_var(value, o)
                            })
                        });
                    }
                    IrStmt::PutStatic { field, value } => {
                        let fk = discarded_reads::field_key(hierarchy, field);
                        if fk.0 == m.class_name && eligible_fields.contains(&fk) {
                            if let IrExpr::ArrayInit {
                                elem: crate::ArrayElemType::Int,
                                elements,
                            } = value
                                && !elements.is_empty()
                                && elements.len() <= 65536
                            {
                                let mut tbl = Vec::with_capacity(elements.len());
                                let mut all_const = true;
                                for el in elements {
                                    if let IrExpr::IntConst(v) = el {
                                        tbl.push(*v);
                                    } else {
                                        all_const = false;
                                        break;
                                    }
                                }
                                if all_const {
                                    candidates.insert(fk, (tbl, ci, mi, si));
                                    continue;
                                }
                            } else if let Some(iv) = init_var_of(value)
                                && let Some((tbl, owners)) = active.remove(&iv)
                            {
                                // Verify none of the initializer vars are referenced later in `<clinit>`.
                                let used_later = owners.iter().any(|&o| {
                                    entry.stmts[si + 1..]
                                        .iter()
                                        .any(|st| stmt_mentions_init_var(st, o))
                                        || term_mentions_init_var(&entry.terminator, o)
                                        || m.blocks[1..].iter().any(|b| {
                                            b.stmts.iter().any(|st| stmt_mentions_init_var(st, o))
                                                || term_mentions_init_var(&b.terminator, o)
                                        })
                                });
                                if !used_later {
                                    candidates.insert(fk, (tbl, ci, mi, si));
                                }
                                continue;
                            }
                        }
                        if expr_has_call_or_effect(value) {
                            break;
                        }
                        active.retain(|_, (_, owners)| {
                            !owners.iter().any(|&o| expr_mentions_init_var(value, o))
                        });
                    }
                    _ => {
                        // Any PutField/Monitor/Expr with call stops the pure `<clinit>` prefix.
                        break;
                    }
                }
            }
        }
    }
    if candidates.is_empty() {
        return 0;
    }

    // 3. Require exactly one `PutStatic` across the entire program for every candidate.
    let mut put_counts: HashMap<StaticFieldKey, usize> = HashMap::new();
    for class_irs in lifted_by_class.iter() {
        for m in class_irs {
            for b in &m.blocks {
                for s in &b.stmts {
                    if let IrStmt::PutStatic { field, .. } = s {
                        let fk = discarded_reads::field_key(hierarchy, field);
                        if candidates.contains_key(&fk) {
                            *put_counts.entry(fk).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    candidates.retain(|fk, _| put_counts.get(fk).copied().unwrap_or(0) == 1);
    if candidates.is_empty() {
        return 0;
    }

    // 4. Global read-only alias verification across every method in the program.
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum AliasVar {
        Temp(u32),
        StackReg(StackReg),
        Local(LocalVar, u32),
    }

    #[derive(Clone, PartialEq, Eq)]
    enum AliasVal {
        Field(StaticFieldKey),
        Poison,
    }

    fn resolve_alias_expr(
        e: &IrExpr,
        webs: &ref_webs::MethodWebs,
        aliases: &HashMap<AliasVar, AliasVal>,
        candidates: &HashSet<StaticFieldKey>,
        hierarchy: &ClassHierarchy,
    ) -> Option<StaticFieldKey> {
        let mut cur = e;
        while let IrExpr::CheckCast { target, expr } = cur {
            if matches!(target, IrType::Array(inner) if matches!(inner.as_ref(), crate::ArrayElemType::Int))
            {
                cur = expr.as_ref();
            } else {
                break;
            }
        }
        match cur {
            IrExpr::GetStatic { field, .. } => {
                let fk = discarded_reads::field_key(hierarchy, field);
                candidates.contains(&fk).then_some(fk)
            }
            IrExpr::Temp(id, _) => match aliases.get(&AliasVar::Temp(*id)) {
                Some(AliasVal::Field(fk)) if candidates.contains(fk) => Some(fk.clone()),
                _ => None,
            },
            IrExpr::StackReg(sr, _) => match aliases.get(&AliasVar::StackReg(*sr)) {
                Some(AliasVal::Field(fk)) if candidates.contains(fk) => Some(fk.clone()),
                _ => None,
            },
            IrExpr::Local(lv, _) if matches!(lv.bucket, crate::TypeBucket::Ref) => {
                let web = webs
                    .expr_web
                    .get(&(cur as *const IrExpr as usize))
                    .copied()
                    .unwrap_or(u32::MAX);
                match aliases.get(&AliasVar::Local(*lv, web)) {
                    Some(AliasVal::Field(fk)) if candidates.contains(fk) => Some(fk.clone()),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn compute_method_aliases(
        m: &IrMethod,
        webs: &ref_webs::MethodWebs,
        candidates: &HashSet<StaticFieldKey>,
        hierarchy: &ClassHierarchy,
        disqualified: &mut HashSet<StaticFieldKey>,
    ) -> HashMap<AliasVar, AliasVal> {
        let mut aliases: HashMap<AliasVar, AliasVal> = HashMap::new();
        // Params can never be a pure alias of a static field.
        for p in &m.params {
            if matches!(p.ir_type, IrType::Ref(_) | IrType::Array(_)) {
                let lv = LocalVar {
                    slot: p.slot,
                    bucket: crate::TypeBucket::Ref,
                };
                let web = webs.param_web.get(&lv).copied().unwrap_or(u32::MAX);
                aliases.insert(AliasVar::Local(lv, web), AliasVal::Poison);
            }
        }
        for _ in 0..4 {
            let mut changed = false;
            for b in &m.blocks {
                for s in &b.stmts {
                    let assign = match s {
                        IrStmt::AssignTemp { id, value, .. } => Some((AliasVar::Temp(*id), value)),
                        IrStmt::AssignStackReg { reg, value, .. } => {
                            Some((AliasVar::StackReg(*reg), value))
                        }
                        IrStmt::AssignLocal { dst, value }
                            if matches!(dst.bucket, crate::TypeBucket::Ref) =>
                        {
                            let web = webs
                                .def_web
                                .get(&(s as *const IrStmt as usize))
                                .copied()
                                .unwrap_or(u32::MAX);
                            Some((AliasVar::Local(*dst, web), value))
                        }
                        _ => None,
                    };
                    if let Some((dst, value)) = assign {
                        let new_val = match resolve_alias_expr(
                            value, webs, &aliases, candidates, hierarchy,
                        ) {
                            Some(fk) => AliasVal::Field(fk),
                            None => AliasVal::Poison,
                        };
                        match aliases.get(&dst).cloned() {
                            None => {
                                aliases.insert(dst, new_val);
                                changed = true;
                            }
                            Some(prev) if prev == new_val => {}
                            Some(prev) => {
                                if let AliasVal::Field(fk) = prev {
                                    disqualified.insert(fk);
                                }
                                if let AliasVal::Field(fk) = new_val {
                                    disqualified.insert(fk);
                                }
                                aliases.insert(dst, AliasVal::Poison);
                                changed = true;
                            }
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        aliases
    }

    fn verify_expr(
        e: &IrExpr,
        allow_ref_read: bool,
        webs: &ref_webs::MethodWebs,
        aliases: &HashMap<AliasVar, AliasVal>,
        candidates: &HashSet<StaticFieldKey>,
        hierarchy: &ClassHierarchy,
        disqualified: &mut HashSet<StaticFieldKey>,
    ) {
        if let Some(fk) = resolve_alias_expr(e, webs, aliases, candidates, hierarchy) {
            if !allow_ref_read {
                disqualified.insert(fk);
            }
            return;
        }
        match e {
            IrExpr::ArrayLoad { elem, array, index } => {
                let ok = matches!(elem, crate::ArrayElemType::Int);
                verify_expr(
                    array,
                    ok,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
                verify_expr(
                    index,
                    false,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
            }
            IrExpr::ArrayLength(inner) => {
                verify_expr(
                    inner,
                    true,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                verify_expr(
                    lhs,
                    false,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
                verify_expr(
                    rhs,
                    false,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::GetField {
                receiver: operand, ..
            }
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. }
            | IrExpr::PostIncField {
                receiver: operand, ..
            } => {
                verify_expr(
                    operand,
                    false,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
            }
            IrExpr::Invoke { receiver, args, .. } => {
                if let Some(r) = receiver {
                    verify_expr(r, false, webs, aliases, candidates, hierarchy, disqualified);
                }
                for a in args {
                    verify_expr(a, false, webs, aliases, candidates, hierarchy, disqualified);
                }
            }
            IrExpr::NewObject { args, .. }
            | IrExpr::NewExternal { args, .. }
            | IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::StringConcat(args) => {
                for a in args {
                    verify_expr(a, false, webs, aliases, candidates, hierarchy, disqualified);
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                verify_cond(cond, webs, aliases, candidates, hierarchy, disqualified);
                verify_expr(
                    then_expr,
                    false,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
                verify_expr(
                    else_expr,
                    false,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
            }
            _ => {}
        }
    }

    fn verify_cond(
        c: &IrCondition,
        webs: &ref_webs::MethodWebs,
        aliases: &HashMap<AliasVar, AliasVal>,
        candidates: &HashSet<StaticFieldKey>,
        hierarchy: &ClassHierarchy,
        disqualified: &mut HashSet<StaticFieldKey>,
    ) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } => {
                verify_expr(
                    lhs,
                    false,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
                verify_expr(
                    rhs,
                    false,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
            }
            IrCondition::RefCmp { lhs, rhs, .. } => {
                let lhs_null = matches!(lhs, IrExpr::Null);
                let rhs_null = matches!(rhs, IrExpr::Null);
                verify_expr(
                    lhs,
                    rhs_null,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
                verify_expr(
                    rhs,
                    lhs_null,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
            }
            IrCondition::IsNull { expr, .. } => {
                verify_expr(
                    expr,
                    true,
                    webs,
                    aliases,
                    candidates,
                    hierarchy,
                    disqualified,
                );
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                verify_cond(a, webs, aliases, candidates, hierarchy, disqualified);
                verify_cond(b, webs, aliases, candidates, hierarchy, disqualified);
            }
        }
    }

    let cand_keys: HashSet<StaticFieldKey> = candidates.keys().cloned().collect();
    let mut disqualified: HashSet<StaticFieldKey> = HashSet::new();
    for (ci, class_irs) in lifted_by_class.iter().enumerate() {
        for (mi, m) in class_irs.iter().enumerate() {
            let webs = ref_webs::compute_ref_local_webs(m);
            let aliases =
                compute_method_aliases(m, &webs, &cand_keys, hierarchy, &mut disqualified);
            for b in &m.blocks {
                for (si, s) in b.stmts.iter().enumerate() {
                    // Check for read of a candidate inside its own `<clinit>` before `PutStatic`.
                    if m.method_name == "<clinit>" {
                        for (fk, &(_, cci, cmi, csi)) in &candidates {
                            if cci == ci && cmi == mi && b.id == m.blocks[0].id && si <= csi {
                                // Any GetStatic of `fk` before its own `PutStatic` disqualifies `fk`.
                                if let Some(hit) = match s {
                                    IrStmt::AssignLocal { value, .. }
                                    | IrStmt::AssignTemp { value, .. }
                                    | IrStmt::AssignStackReg { value, .. }
                                    | IrStmt::PutStatic { value, .. }
                                    | IrStmt::Expr(value)
                                    | IrStmt::MonitorEnter(value)
                                    | IrStmt::MonitorExit(value) => resolve_alias_expr(
                                        value, &webs, &aliases, &cand_keys, hierarchy,
                                    ),
                                    _ => None,
                                } && &hit == fk
                                {
                                    disqualified.insert(fk.clone());
                                }
                            }
                        }
                    }
                    match s {
                        IrStmt::AssignLocal { dst, value }
                            if matches!(dst.bucket, crate::TypeBucket::Ref) =>
                        {
                            verify_expr(
                                value,
                                true,
                                &webs,
                                &aliases,
                                &cand_keys,
                                hierarchy,
                                &mut disqualified,
                            );
                        }
                        IrStmt::AssignTemp { value, .. } | IrStmt::AssignStackReg { value, .. } => {
                            verify_expr(
                                value,
                                true,
                                &webs,
                                &aliases,
                                &cand_keys,
                                hierarchy,
                                &mut disqualified,
                            );
                        }
                        IrStmt::AssignLocal { value, .. }
                        | IrStmt::PutStatic { value, .. }
                        | IrStmt::Expr(value)
                        | IrStmt::MonitorEnter(value)
                        | IrStmt::MonitorExit(value) => {
                            verify_expr(
                                value,
                                false,
                                &webs,
                                &aliases,
                                &cand_keys,
                                hierarchy,
                                &mut disqualified,
                            );
                        }
                        IrStmt::ArrayStore {
                            array,
                            index,
                            value,
                            ..
                        } => {
                            verify_expr(
                                array,
                                false,
                                &webs,
                                &aliases,
                                &cand_keys,
                                hierarchy,
                                &mut disqualified,
                            );
                            verify_expr(
                                index,
                                false,
                                &webs,
                                &aliases,
                                &cand_keys,
                                hierarchy,
                                &mut disqualified,
                            );
                            verify_expr(
                                value,
                                false,
                                &webs,
                                &aliases,
                                &cand_keys,
                                hierarchy,
                                &mut disqualified,
                            );
                        }
                        IrStmt::PutField {
                            receiver, value, ..
                        } => {
                            verify_expr(
                                receiver,
                                false,
                                &webs,
                                &aliases,
                                &cand_keys,
                                hierarchy,
                                &mut disqualified,
                            );
                            verify_expr(
                                value,
                                false,
                                &webs,
                                &aliases,
                                &cand_keys,
                                hierarchy,
                                &mut disqualified,
                            );
                        }
                    }
                }
                match &b.terminator {
                    IrTerminator::CondBranch { cond, .. } => {
                        verify_cond(
                            cond,
                            &webs,
                            &aliases,
                            &cand_keys,
                            hierarchy,
                            &mut disqualified,
                        );
                    }
                    IrTerminator::Switch { expr, .. }
                    | IrTerminator::Return(Some(expr))
                    | IrTerminator::Throw(expr) => {
                        verify_expr(
                            expr,
                            false,
                            &webs,
                            &aliases,
                            &cand_keys,
                            hierarchy,
                            &mut disqualified,
                        );
                    }
                    _ => {}
                }
            }
        }
    }
    candidates.retain(|fk, _| !disqualified.contains(fk));
    if candidates.is_empty() {
        return 0;
    }

    // 5. Rewrite constant-index loads `arr[IntConst(i)]` and `arr.length` across all methods.
    let tables: HashMap<StaticFieldKey, Vec<i32>> = candidates
        .iter()
        .map(|(fk, (tbl, _, _, _))| (fk.clone(), tbl.clone()))
        .collect();
    let valid_keys: HashSet<StaticFieldKey> = tables.keys().cloned().collect();

    fn fold_expr(
        e: &mut IrExpr,
        webs: &ref_webs::MethodWebs,
        aliases: &HashMap<AliasVar, AliasVal>,
        tables: &HashMap<StaticFieldKey, Vec<i32>>,
        valid_keys: &HashSet<StaticFieldKey>,
        hierarchy: &ClassHierarchy,
    ) -> usize {
        let mut count = 0usize;
        match e {
            IrExpr::ArrayLoad { elem, array, index } => {
                count += fold_expr(array, webs, aliases, tables, valid_keys, hierarchy);
                count += fold_expr(index, webs, aliases, tables, valid_keys, hierarchy);
                if matches!(elem, crate::ArrayElemType::Int)
                    && let IrExpr::IntConst(idx) = index.as_ref()
                    && *idx >= 0
                    && let Some(fk) =
                        resolve_alias_expr(array, webs, aliases, valid_keys, hierarchy)
                    && let Some(tbl) = tables.get(&fk)
                    && (*idx as usize) < tbl.len()
                {
                    *e = IrExpr::IntConst(tbl[*idx as usize]);
                    return count + 1;
                }
            }
            IrExpr::ArrayLength(inner) => {
                count += fold_expr(inner, webs, aliases, tables, valid_keys, hierarchy);
                if let Some(fk) = resolve_alias_expr(inner, webs, aliases, valid_keys, hierarchy)
                    && let Some(tbl) = tables.get(&fk)
                {
                    *e = IrExpr::IntConst(tbl.len() as i32);
                    return count + 1;
                }
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                count += fold_expr(lhs, webs, aliases, tables, valid_keys, hierarchy);
                count += fold_expr(rhs, webs, aliases, tables, valid_keys, hierarchy);
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::GetField {
                receiver: operand, ..
            }
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. }
            | IrExpr::PostIncField {
                receiver: operand, ..
            } => {
                count += fold_expr(operand, webs, aliases, tables, valid_keys, hierarchy);
            }
            IrExpr::Invoke { receiver, args, .. } => {
                if let Some(r) = receiver {
                    count += fold_expr(r, webs, aliases, tables, valid_keys, hierarchy);
                }
                for a in args {
                    count += fold_expr(a, webs, aliases, tables, valid_keys, hierarchy);
                }
            }
            IrExpr::NewObject { args, .. }
            | IrExpr::NewExternal { args, .. }
            | IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::StringConcat(args) => {
                for a in args {
                    count += fold_expr(a, webs, aliases, tables, valid_keys, hierarchy);
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                count += fold_cond(cond, webs, aliases, tables, valid_keys, hierarchy);
                count += fold_expr(then_expr, webs, aliases, tables, valid_keys, hierarchy);
                count += fold_expr(else_expr, webs, aliases, tables, valid_keys, hierarchy);
            }
            _ => {}
        }
        count
    }

    fn fold_cond(
        c: &mut IrCondition,
        webs: &ref_webs::MethodWebs,
        aliases: &HashMap<AliasVar, AliasVal>,
        tables: &HashMap<StaticFieldKey, Vec<i32>>,
        valid_keys: &HashSet<StaticFieldKey>,
        hierarchy: &ClassHierarchy,
    ) -> usize {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                fold_expr(lhs, webs, aliases, tables, valid_keys, hierarchy)
                    + fold_expr(rhs, webs, aliases, tables, valid_keys, hierarchy)
            }
            IrCondition::IsNull { expr, .. } => {
                fold_expr(expr, webs, aliases, tables, valid_keys, hierarchy)
            }
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                fold_cond(a, webs, aliases, tables, valid_keys, hierarchy)
                    + fold_cond(b, webs, aliases, tables, valid_keys, hierarchy)
            }
        }
    }

    fn collect_used_alias_vars_expr(
        e: &IrExpr,
        webs: &ref_webs::MethodWebs,
        used: &mut HashSet<AliasVar>,
    ) {
        match e {
            IrExpr::Temp(id, _) => {
                used.insert(AliasVar::Temp(*id));
            }
            IrExpr::StackReg(sr, _) => {
                used.insert(AliasVar::StackReg(*sr));
            }
            IrExpr::Local(lv, _) if matches!(lv.bucket, crate::TypeBucket::Ref) => {
                let web = webs
                    .expr_web
                    .get(&(e as *const IrExpr as usize))
                    .copied()
                    .unwrap_or(u32::MAX);
                used.insert(AliasVar::Local(*lv, web));
            }
            IrExpr::BinOp { lhs, rhs, .. } => {
                collect_used_alias_vars_expr(lhs, webs, used);
                collect_used_alias_vars_expr(rhs, webs, used);
            }
            IrExpr::UnOp { operand, .. }
            | IrExpr::ArrayLength(operand)
            | IrExpr::GetField {
                receiver: operand, ..
            }
            | IrExpr::NewArray {
                length: operand, ..
            }
            | IrExpr::CheckCast { expr: operand, .. }
            | IrExpr::InstanceOf { expr: operand, .. }
            | IrExpr::PostIncField {
                receiver: operand, ..
            } => collect_used_alias_vars_expr(operand, webs, used),
            IrExpr::ArrayLoad { array, index, .. } => {
                collect_used_alias_vars_expr(array, webs, used);
                collect_used_alias_vars_expr(index, webs, used);
            }
            IrExpr::Invoke { receiver, args, .. } => {
                if let Some(r) = receiver {
                    collect_used_alias_vars_expr(r, webs, used);
                }
                for a in args {
                    collect_used_alias_vars_expr(a, webs, used);
                }
            }
            IrExpr::NewObject { args, .. }
            | IrExpr::NewExternal { args, .. }
            | IrExpr::MultiANewArray { dims: args, .. }
            | IrExpr::ArrayInit { elements: args, .. }
            | IrExpr::StringConcat(args) => {
                for a in args {
                    collect_used_alias_vars_expr(a, webs, used);
                }
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ..
            } => {
                collect_used_alias_vars_cond(cond, webs, used);
                collect_used_alias_vars_expr(then_expr, webs, used);
                collect_used_alias_vars_expr(else_expr, webs, used);
            }
            _ => {}
        }
    }

    fn collect_used_alias_vars_cond(
        c: &IrCondition,
        webs: &ref_webs::MethodWebs,
        used: &mut HashSet<AliasVar>,
    ) {
        match c {
            IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
                collect_used_alias_vars_expr(lhs, webs, used);
                collect_used_alias_vars_expr(rhs, webs, used);
            }
            IrCondition::IsNull { expr, .. } => collect_used_alias_vars_expr(expr, webs, used),
            IrCondition::And(a, b) | IrCondition::Or(a, b) => {
                collect_used_alias_vars_cond(a, webs, used);
                collect_used_alias_vars_cond(b, webs, used);
            }
        }
    }

    let mut total_folded = 0usize;
    for (ci, class_irs) in lifted_by_class.iter_mut().enumerate() {
        for (mi, m) in class_irs.iter_mut().enumerate() {
            // Skip the `<clinit>` that initializes one of these tables itself.
            if m.method_name == "<clinit>"
                && candidates
                    .values()
                    .any(|&(_, cci, cmi, _)| cci == ci && cmi == mi)
            {
                continue;
            }
            let webs = ref_webs::compute_ref_local_webs(m);
            let mut dummy_disq = HashSet::new();
            let aliases = compute_method_aliases(m, &webs, &valid_keys, hierarchy, &mut dummy_disq);
            let mut method_folded = 0usize;
            for b in &mut m.blocks {
                for s in &mut b.stmts {
                    match s {
                        IrStmt::AssignLocal { value, .. }
                        | IrStmt::AssignTemp { value, .. }
                        | IrStmt::AssignStackReg { value, .. }
                        | IrStmt::PutStatic { value, .. }
                        | IrStmt::Expr(value)
                        | IrStmt::MonitorEnter(value)
                        | IrStmt::MonitorExit(value) => {
                            method_folded +=
                                fold_expr(value, &webs, &aliases, &tables, &valid_keys, hierarchy);
                        }
                        IrStmt::ArrayStore {
                            array,
                            index,
                            value,
                            ..
                        } => {
                            method_folded +=
                                fold_expr(array, &webs, &aliases, &tables, &valid_keys, hierarchy);
                            method_folded +=
                                fold_expr(index, &webs, &aliases, &tables, &valid_keys, hierarchy);
                            method_folded +=
                                fold_expr(value, &webs, &aliases, &tables, &valid_keys, hierarchy);
                        }
                        IrStmt::PutField {
                            receiver, value, ..
                        } => {
                            method_folded += fold_expr(
                                receiver,
                                &webs,
                                &aliases,
                                &tables,
                                &valid_keys,
                                hierarchy,
                            );
                            method_folded +=
                                fold_expr(value, &webs, &aliases, &tables, &valid_keys, hierarchy);
                        }
                    }
                }
                match &mut b.terminator {
                    IrTerminator::CondBranch { cond, .. } => {
                        method_folded +=
                            fold_cond(cond, &webs, &aliases, &tables, &valid_keys, hierarchy);
                    }
                    IrTerminator::Switch { expr, .. }
                    | IrTerminator::Return(Some(expr))
                    | IrTerminator::Throw(expr) => {
                        method_folded +=
                            fold_expr(expr, &webs, &aliases, &tables, &valid_keys, hierarchy);
                    }
                    _ => {}
                }
            }
            if method_folded > 0 {
                total_folded += method_folded;
                // Remove dead `var = client.constPool` (or same-class) loads whose var now has 0 uses.
                let post_webs = ref_webs::compute_ref_local_webs(m);
                let mut used_vars: HashSet<AliasVar> = HashSet::new();
                for b in &m.blocks {
                    for s in &b.stmts {
                        match s {
                            IrStmt::AssignLocal { value, .. }
                            | IrStmt::AssignTemp { value, .. }
                            | IrStmt::AssignStackReg { value, .. }
                            | IrStmt::PutStatic { value, .. }
                            | IrStmt::Expr(value)
                            | IrStmt::MonitorEnter(value)
                            | IrStmt::MonitorExit(value) => {
                                collect_used_alias_vars_expr(value, &post_webs, &mut used_vars);
                            }
                            IrStmt::ArrayStore {
                                array,
                                index,
                                value,
                                ..
                            } => {
                                collect_used_alias_vars_expr(array, &post_webs, &mut used_vars);
                                collect_used_alias_vars_expr(index, &post_webs, &mut used_vars);
                                collect_used_alias_vars_expr(value, &post_webs, &mut used_vars);
                            }
                            IrStmt::PutField {
                                receiver, value, ..
                            } => {
                                collect_used_alias_vars_expr(receiver, &post_webs, &mut used_vars);
                                collect_used_alias_vars_expr(value, &post_webs, &mut used_vars);
                            }
                        }
                    }
                    match &b.terminator {
                        IrTerminator::CondBranch { cond, .. } => {
                            collect_used_alias_vars_cond(cond, &post_webs, &mut used_vars);
                        }
                        IrTerminator::Switch { expr, .. }
                        | IrTerminator::Return(Some(expr))
                        | IrTerminator::Throw(expr) => {
                            collect_used_alias_vars_expr(expr, &post_webs, &mut used_vars);
                        }
                        _ => {}
                    }
                }
                let owner_cls = m.class_name.clone();
                for b in &mut m.blocks {
                    b.stmts.retain(|s| {
                        let (dst, val) = match s {
                            IrStmt::AssignTemp { id, value, .. } => (AliasVar::Temp(*id), value),
                            IrStmt::AssignStackReg { reg, value, .. } => {
                                (AliasVar::StackReg(*reg), value)
                            }
                            IrStmt::AssignLocal { dst, value }
                                if matches!(dst.bucket, crate::TypeBucket::Ref) =>
                            {
                                let web = post_webs
                                    .def_web
                                    .get(&(s as *const IrStmt as usize))
                                    .copied()
                                    .unwrap_or(u32::MAX);
                                (AliasVar::Local(*dst, web), value)
                            }
                            _ => return true,
                        };
                        if !used_vars.contains(&dst)
                            && let IrExpr::GetStatic { field, .. } = val
                        {
                            let fk = discarded_reads::field_key(hierarchy, field);
                            if valid_keys.contains(&fk) && (fk.0 == "client" || fk.0 == owner_cls) {
                                return false;
                            }
                        }
                        true
                    });
                }
                simplify_int_obfuscations(m);
            }
        }
    }
    total_folded
}

#[cfg(test)]
mod jagstring_tests {
    use super::decode_jagstring_bytes;

    #[test]
    fn decodes_rs2_jagstring_escapes() {
        assert_eq!(
            decode_jagstring_bytes("Sprites geladen)3", 40, 45, 43, 48, true),
            "Sprites geladen."
        );
        assert_eq!(
            decode_jagstring_bytes("<)4col>", 40, 45, 43, 48, true),
            "</col>"
        );
        assert_eq!(
            decode_jagstring_bytes("Moteur son pr-Bpar-B", 40, 45, 43, 48, true),
            "Moteur son préparé"
        );
        assert_eq!(
            decode_jagstring_bytes(
                "Sie k-Onnen sich selbst nicht auf Ihre Freunde)2Liste setzen(Q",
                40,
                45,
                43,
                48,
                true
            ),
            "Sie können sich selbst nicht auf Ihre Freunde-Liste setzen!"
        );
        assert_eq!(
            decode_jagstring_bytes(" s(West connect-B)3", 40, 45, 43, 48, true),
            " s'est connecté."
        );
    }
}

#[cfg(test)]
mod static_init_tests {
    use super::*;
    use lazarus_classfile::{AccessFlags, ConstantPool, FieldInfo, MemberRef, ReturnType};

    use crate::types::ArrayElemType;

    fn class(fields: &[&str]) -> ClassFile {
        ClassFile {
            minor_version: 0,
            major_version: 49,
            constant_pool: ConstantPool {
                entries: Vec::new(),
            },
            access_flags: AccessFlags(AccessFlags::PUBLIC),
            this_class: "A".to_string(),
            super_class: Some("java/lang/Object".to_string()),
            interfaces: Vec::new(),
            fields: fields
                .iter()
                .map(|n| FieldInfo {
                    access_flags: AccessFlags(AccessFlags::STATIC),
                    name: n.to_string(),
                    descriptor: "[I".to_string(),
                    constant_value: None,
                    signature: None,
                })
                .collect(),
            methods: Vec::new(),
            source_file: None,
            signature: None,
            inner_classes: Vec::new(),
        }
    }

    fn field(owner: &str, name: &str) -> MemberRef {
        MemberRef {
            owner: owner.to_string(),
            name: name.to_string(),
            descriptor: "[I".to_string(),
            is_interface: false,
        }
    }

    #[test]
    fn pruning_unread_bindings_keeps_effects_and_reads_in_other_blocks() {
        use crate::types::{BinOp, TypeBucket};
        use lazarus_classfile::{BaseType, FieldType};

        let mut cf = class(&["x", "stamp"]);
        for f in &mut cf.fields {
            f.descriptor = "I".into();
            f.access_flags = AccessFlags::default();
        }
        cf.fields[1].access_flags = AccessFlags(AccessFlags::VOLATILE_OR_BRIDGE);
        let hierarchy = ClassHierarchy::from_classes(&[cf]);
        let read = |name| IrExpr::GetField {
            receiver: Box::new(IrExpr::This("A".into())),
            field: MemberRef {
                descriptor: "I".into(),
                ..field("A", name)
            },
            ty: IrType::Int,
        };
        let dead = LocalVar {
            slot: 1,
            bucket: TypeBucket::Int,
        };
        let live = LocalVar { slot: 2, ..dead };
        let reg = StackReg {
            slot: 0,
            bucket: TypeBucket::Int,
        };
        let shift = IrExpr::BinOp {
            op: BinOp::IShr,
            ty: IrType::Int,
            lhs: Box::new(read("x")),
            rhs: Box::new(IrExpr::IntConst(9)),
        };
        let divide = IrExpr::BinOp {
            op: BinOp::IDiv,
            ty: IrType::Int,
            lhs: Box::new(IrExpr::IntConst(1)),
            rhs: Box::new(IrExpr::Local(live, IrType::Int)),
        };
        let live_store = IrStmt::AssignLocal {
            dst: live,
            value: IrExpr::IntConst(0),
        };
        let mut method = clinit(vec![], vec![], vec![]);
        method.is_static = false;
        method.method_name = "render".into();
        method.descriptor = "()I".into();
        method.return_type = ReturnType::Type(FieldType::Base(BaseType::Int));
        method.blocks = vec![
            block(
                0,
                vec![
                    IrStmt::AssignLocal {
                        dst: dead,
                        value: shift,
                    },
                    IrStmt::AssignTemp {
                        id: 1,
                        ty: IrType::Int,
                        value: IrExpr::Local(dead, IrType::Int),
                    },
                    IrStmt::AssignStackReg {
                        reg,
                        ty: IrType::Int,
                        value: IrExpr::Temp(1, IrType::Int),
                    },
                    IrStmt::AssignTemp {
                        id: 2,
                        ty: IrType::Int,
                        value: read("stamp"),
                    },
                    live_store.clone(),
                ],
                IrTerminator::Goto(1),
            ),
            block(
                1,
                vec![IrStmt::AssignLocal {
                    dst: dead,
                    value: divide.clone(),
                }],
                IrTerminator::Return(Some(IrExpr::Local(live, IrType::Int))),
            ),
        ];
        method.locals = BTreeMap::from([(dead, IrType::Int), (live, IrType::Int)]);
        method.stack_regs.insert(reg, IrType::Int);
        prune_unused_assignments(&mut method, &hierarchy);
        assert_eq!(
            method.blocks[0].stmts,
            [IrStmt::Expr(read("stamp")), live_store]
        );
        assert_eq!(method.blocks[1].stmts, [IrStmt::Expr(divide)]);
        assert_eq!(method.locals, BTreeMap::from([(live, IrType::Int)]));
        assert!(method.stack_regs.is_empty());
    }

    #[test]
    fn removing_a_store_discards_the_field_value_but_preserves_receiver_effects() {
        let mut cf = class(&["source", "dead", "observed"]);
        for f in &mut cf.fields {
            f.access_flags = AccessFlags::default();
        }
        cf.fields[2].access_flags = AccessFlags(AccessFlags::VOLATILE_OR_BRIDGE);
        let classes = [cf];
        let hierarchy = ClassHierarchy::from_classes(&classes);
        let this = IrExpr::This("A".into());
        let next = IrExpr::Invoke {
            kind: InvokeKind::Static,
            method: MemberRef {
                descriptor: "()LA;".into(),
                ..field("Factory", "next")
            },
            receiver: None,
            args: vec![],
            ret_ty: IrType::Ref("A".into()),
        };
        let read = |name, receiver| IrExpr::GetField {
            field: field("A", name),
            receiver: Box::new(receiver),
            ty: IrType::Array(Box::new(ArrayElemType::Int)),
        };
        let write = |name, value| IrStmt::PutField {
            field: field("A", name),
            receiver: this.clone(),
            value,
        };
        let volatile_read = read("observed", this.clone());
        let volatile_write = write("observed", IrExpr::Null);
        let body = vec![
            write("source", IrExpr::Null),
            write("dead", read("source", this.clone())),
            write("dead", read("source", next.clone())),
            write("dead", volatile_read.clone()),
            volatile_write.clone(),
        ];
        let mut method = clinit(vec![], vec![], vec![]);
        method.is_static = false;
        method.method_name = "work".into();
        method.blocks = vec![block(0, body, IrTerminator::Return(None))];
        let mut methods = [vec![method]];
        let dead = strip_dead_write_only_fields(&classes, &mut methods, &hierarchy);
        assert_eq!(
            dead,
            HashSet::from([
                ("A".into(), "source".into(), "[I".into()),
                ("A".into(), "dead".into(), "[I".into())
            ])
        );
        let stmts = &methods[0][0].blocks[0].stmts;
        assert!(
            matches!(&stmts[0], IrStmt::Expr(IrExpr::Invoke { method, args, .. })
            if method.owner == "java/util/Objects" && method.name == "requireNonNull" && args == &[next])
        );
        assert_eq!(&stmts[1..], [IrStmt::Expr(volatile_read), volatile_write]);
    }

    #[test]
    fn a_discarded_chain_needs_a_check_if_the_constructor_can_leak_a_null_field() {
        let mut holder = class(&["link"]);
        holder.this_class = "Holder".into();
        holder.fields[0].descriptor = "LA;".into();
        holder.fields[0].access_flags = AccessFlags::default();
        let mut reader = class(&["holder", "payload"]);
        reader.fields[0].descriptor = "LHolder;".into();
        for f in &mut reader.fields {
            f.access_flags = AccessFlags::default();
        }
        let classes = [holder, reader];
        let hierarchy = ClassHierarchy::from_classes(&classes);
        let link = MemberRef {
            descriptor: "LA;".into(),
            ..field("Holder", "link")
        };
        let outer = MemberRef {
            descriptor: "LHolder;".into(),
            ..field("A", "holder")
        };
        let get = |receiver, field: &MemberRef, ty| IrExpr::GetField {
            field: field.clone(),
            receiver: Box::new(receiver),
            ty,
        };
        let holder_this = IrExpr::This("Holder".into());
        let value = IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: crate::types::TypeBucket::Ref,
            },
            IrType::Ref("A".into()),
        );
        let assign = IrStmt::PutField {
            field: link.clone(),
            receiver: holder_this.clone(),
            value,
        };
        let check = IrStmt::Expr(IrExpr::Invoke {
            kind: InvokeKind::Virtual,
            method: MemberRef {
                descriptor: "()V".into(),
                ..field("A", "touch")
            },
            receiver: Some(Box::new(get(
                holder_this.clone(),
                &link,
                IrType::Ref("A".into()),
            ))),
            args: vec![],
            ret_ty: IrType::Void,
        });
        let publish = IrStmt::PutStatic {
            field: MemberRef {
                descriptor: "LHolder;".into(),
                ..field("Registry", "saved")
            },
            value: holder_this,
        };
        let before = [IrStmt::PutField {
            field: outer.clone(),
            receiver: IrExpr::This("A".into()),
            value: IrExpr::NewObject {
                class: "Holder".into(),
                ctor_desc: "(LA;)V".into(),
                args: vec![IrExpr::This("A".into())],
            },
        }];
        let load_holder = get(
            IrExpr::This("A".into()),
            &outer,
            IrType::Ref("Holder".into()),
        );
        let read = get(load_holder.clone(), &link, IrType::Ref("A".into()));
        let read = get(
            read,
            &field("A", "payload"),
            IrType::Array(Box::new(ArrayElemType::Int)),
        );
        for (body, needs_check) in [
            (vec![assign.clone(), check.clone()], false),
            (vec![assign.clone(), publish, check.clone()], true),
            (vec![assign.clone(), check.clone(), assign.clone()], true),
            (vec![assign], true),
        ] {
            let mut ctor = clinit(vec![], vec![], vec![]);
            ctor.class_name = "Holder".into();
            ctor.method_name = "<init>".into();
            ctor.descriptor = "(LA;)V".into();
            ctor.is_static = false;
            ctor.blocks = vec![block(0, body, IrTerminator::Return(None))];
            let reads = discarded_reads::DiscardedReads::analyze(
                &classes,
                &[vec![ctor], vec![]],
                &hierarchy,
            );
            assert_eq!(
                reads
                    .discard(&read, "A", &HashSet::new(), &before, &HashSet::new())
                    .is_some(),
                needs_check
            );
            // Without the local assignment the outer receiver is also nullable.
            let effect = reads.discard(&read, "A", &HashSet::new(), &[], &HashSet::new());
            let Some(IrStmt::Expr(IrExpr::Invoke { args, .. })) = effect else {
                panic!("expected a receiver null check");
            };
            if needs_check {
                assert!(
                    matches!(&args[..], [IrExpr::GetField { receiver, field, .. }]
                    if field == &link && matches!(receiver.as_ref(), IrExpr::Invoke { method, args, .. }
                        if method.name == "requireNonNull" && args == std::slice::from_ref(&load_holder)))
                );
            } else {
                assert_eq!(args, std::slice::from_ref(&load_holder));
            }
        }
    }

    /// JVMS §5.4.3.2. The 742 resize path writes the shell's width through the client subclass.
    #[test]
    fn inherited_static_fields_keep_their_declaring_owner() {
        let base = class(&["width", "mode", "flags"]);
        let mut interface = class(&["flags"]);
        interface.this_class = "Config".into();
        interface.access_flags = AccessFlags(AccessFlags::INTERFACE | AccessFlags::ABSTRACT);
        let mut child = class(&["mode"]);
        child.this_class = "B".into();
        child.super_class = Some("A".into());
        child.interfaces.push("Config".into());
        child.fields[0].descriptor = "I".into();
        let hierarchy = ClassHierarchy::from_classes(&[base, interface, child]);

        for (name, owner) in [("width", "A"), ("mode", "A"), ("flags", "Config")] {
            assert_eq!(
                hierarchy.resolve_static_field(field("B", name)),
                field(owner, name)
            );
        }
        let child_mode = MemberRef {
            descriptor: "I".into(),
            ..field("B", "mode")
        };
        assert_eq!(
            hierarchy.resolve_static_field(child_mode.clone()),
            child_mode
        );
        let unknown = field("external/C", "width");
        assert_eq!(hierarchy.resolve_static_field(unknown.clone()), unknown);
    }

    /// JVMS §6.5 getstatic reads the resolved field even if an ancestor has a constant of the same name.
    #[test]
    fn a_subclass_field_does_not_fold_to_a_hidden_superclass_constant() {
        let mut base = class(&["width"]);
        base.fields[0].descriptor = "I".into();
        let mut child = base.clone();
        child.this_class = "B".into();
        child.super_class = Some("A".into());
        let hierarchy = ClassHierarchy::from_classes(&[base, child]);
        let constants = HashMap::from([(("A".into(), "width".into(), "I".into()), 765)]);
        let read = IrExpr::GetStatic {
            field: MemberRef {
                descriptor: "I".into(),
                ..field("B", "width")
            },
            ty: IrType::Int,
        };
        assert!(eval_range_int(&read, &HashMap::new(), &constants, &hierarchy).is_none());
    }

    fn put(name: &str, value: IrExpr) -> IrStmt {
        IrStmt::PutStatic {
            field: field("A", name),
            value,
        }
    }

    fn get(owner: &str, name: &str) -> IrExpr {
        IrExpr::GetStatic {
            field: field(owner, name),
            ty: IrType::Array(Box::new(ArrayElemType::Int)),
        }
    }

    fn new_ints(n: IrExpr) -> IrExpr {
        IrExpr::NewArray {
            elem: ArrayElemType::Int,
            length: Box::new(n),
        }
    }

    fn array_temp(id: u32, init: IrExpr) -> (IrStmt, IrExpr) {
        let ty = init.ty();
        (
            IrStmt::AssignTemp {
                id,
                ty: ty.clone(),
                value: init,
            },
            IrExpr::Temp(id, ty),
        )
    }

    fn store(array: &IrExpr, index: i32, value: IrExpr) -> IrStmt {
        let IrType::Array(elem) = array.ty() else {
            unreachable!()
        };
        IrStmt::ArrayStore {
            elem: *elem,
            array: array.clone(),
            index: IrExpr::IntConst(index),
            value,
        }
    }

    #[test]
    fn nested_rows_fold_into_the_static_field_with_their_default_slots() {
        let elem = ArrayElemType::Array(Box::new(ArrayElemType::Int));
        let (alloc_rows, rows) = array_temp(
            0,
            IrExpr::NewArray {
                elem: elem.clone(),
                length: Box::new(IrExpr::IntConst(3)),
            },
        );
        let empty_row = new_ints(IrExpr::IntConst(2));
        let (alloc_row, row) = array_temp(1, empty_row.clone());
        let field = MemberRef {
            descriptor: "[[I".into(),
            ..field("A", "rows")
        };
        let stmts = vec![
            alloc_rows,
            store(&rows, 0, empty_row.clone()),
            alloc_row,
            store(&row, 1, IrExpr::IntConst(7)),
            store(&rows, 2, row),
            IrStmt::PutStatic {
                field: field.clone(),
                value: rows,
            },
        ];
        let mut m = clinit(stmts, vec![], vec![]);
        deobfuscate_method(
            &mut m,
            &BTreeSet::new(),
            &ParamRangeMap::new(),
            &HashMap::new(),
            &ClassHierarchy::from_classes(&[]),
        );

        let filled_row = IrExpr::ArrayInit {
            elem: ArrayElemType::Int,
            elements: vec![IrExpr::IntConst(0), IrExpr::IntConst(7)],
        };
        assert_eq!(
            m.blocks[0].stmts,
            [IrStmt::PutStatic {
                field,
                value: IrExpr::ArrayInit {
                    elem,
                    elements: vec![empty_row, IrExpr::Null, filled_row]
                },
            }]
        );
    }

    #[test]
    fn extending_a_literal_preserves_reads_and_bounds_checks() {
        let elem = ArrayElemType::Array(Box::new(ArrayElemType::Int));
        let (init, rows) = array_temp(
            0,
            IrExpr::ArrayInit {
                elem: elem.clone(),
                elements: vec![IrExpr::Null, get("B", "row"), IrExpr::Null],
            },
        );
        let read_row = IrExpr::ArrayLoad {
            elem,
            array: Box::new(rows.clone()),
            index: Box::new(IrExpr::IntConst(1)),
        };
        for write in [
            store(&rows, 1, IrExpr::Null),    // would drop a static read
            store(&rows, 0, get("C", "row")), // would reorder static reads
            store(&rows, 2, read_row),        // needs the partially initialized array
            store(&rows, 3, IrExpr::Null),    // would throw
        ] {
            let mut def = init.clone();
            assert_eq!(fold_array_stores(&mut def, &[write]), 0);
            assert_eq!(def, init);
        }
    }

    fn block(id: u32, stmts: Vec<IrStmt>, terminator: IrTerminator) -> IrBlock {
        IrBlock {
            id,
            start_pc: id,
            stmts,
            terminator,
            exception_edges: Vec::new(),
            is_handler_entry: false,
            handler_catch_type: None,
        }
    }

    /// `<clinit>`: `first`; a loop running `body`; then `last`
    fn clinit(first: Vec<IrStmt>, body: Vec<IrStmt>, last: Vec<IrStmt>) -> IrMethod {
        let i = IrExpr::Local(
            LocalVar {
                slot: 0,
                bucket: crate::types::TypeBucket::Int,
            },
            IrType::Int,
        );
        IrMethod {
            class_name: "A".to_string(),
            method_name: "<clinit>".to_string(),
            descriptor: "()V".to_string(),
            is_static: true,
            params: Vec::new(),
            return_type: ReturnType::Void,
            blocks: vec![
                block(0, first, IrTerminator::Goto(1)),
                block(
                    1,
                    Vec::new(),
                    IrTerminator::CondBranch {
                        cond: IrCondition::IntCmp {
                            op: CmpOp::Lt,
                            lhs: i,
                            rhs: IrExpr::IntConst(8),
                        },
                        true_target: 2,
                        false_target: 3,
                    },
                ),
                block(2, body, IrTerminator::Goto(1)),
                block(3, last, IrTerminator::Return(None)),
            ],
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        }
    }

    fn fill(name: &str) -> IrStmt {
        IrStmt::ArrayStore {
            elem: ArrayElemType::Int,
            array: get("A", name),
            index: IrExpr::IntConst(0),
            value: IrExpr::IntConst(1),
        }
    }

    /// The fields given their value at the declaration, and what is left of `<clinit>`.
    fn run(cf: &ClassFile, mut m: IrMethod) -> (BTreeSet<String>, usize) {
        let mut hoisted = HashMap::new();
        let none = HashSet::new();
        hoist_unobserved_static_inits(cf, &mut m, &mut hoisted, &none, &none, &none);
        let names = hoisted.keys().map(|(_, n, _)| n.clone()).collect();
        (names, m.blocks.iter().map(|b| b.stmts.len()).sum())
    }

    #[test]
    fn a_store_after_a_loop_that_cannot_see_it_moves_to_the_declaration() {
        let cf = class(&["size", "table", "cache", "sized"]);
        let tail = || {
            vec![
                put("cache", new_ints(IrExpr::IntConst(50))),
                put("sized", new_ints(get("A", "size"))),
            ]
        };
        let size = || {
            IrExpr::Local(
                LocalVar {
                    slot: 1,
                    bucket: crate::types::TypeBucket::Int,
                },
                IrType::Int,
            )
        };
        // `size` gets a value only `<clinit>` knows, so `sized`, which reads it, stays
        let m = clinit(
            vec![
                put("size", size()),
                put("table", new_ints(IrExpr::IntConst(8))),
            ],
            vec![fill("table")],
            tail(),
        );
        let (names, left) = run(&cf, m);
        assert_eq!(
            names,
            BTreeSet::from(["table".to_string(), "cache".to_string()])
        );
        assert_eq!(left, 3);
        // with a constant `size` (declared before `sized`), it moves too
        let m = clinit(
            vec![
                put("size", IrExpr::IntConst(4)),
                put("table", new_ints(IrExpr::IntConst(8))),
            ],
            vec![fill("table")],
            tail(),
        );
        let (names, left) = run(&cf, m);
        assert_eq!(names.len(), 4);
        assert_eq!(left, 1);
    }

    #[test]
    fn a_store_after_something_that_could_see_it_stays() {
        let cf = class(&["table", "cache"]);
        // the loop reads `cache` (still null in Java)
        let reads = clinit(
            Vec::new(),
            vec![IrStmt::Expr(IrExpr::ArrayLength(Box::new(get(
                "A", "cache",
            ))))],
            vec![put("cache", new_ints(IrExpr::IntConst(50)))],
        );
        assert!(run(&cf, reads).0.is_empty());
        // the loop touches another class's static, whose initializer could read it
        let other = clinit(
            Vec::new(),
            vec![IrStmt::Expr(IrExpr::ArrayLength(Box::new(get("B", "x"))))],
            vec![put("cache", new_ints(IrExpr::IntConst(50)))],
        );
        assert!(run(&cf, other).0.is_empty());
        // the store is inside the loop
        let looped = clinit(
            Vec::new(),
            vec![put("cache", new_ints(IrExpr::IntConst(50)))],
            Vec::new(),
        );
        assert!(run(&cf, looped).0.is_empty());
    }

    #[test]
    fn jdk_exception_hierarchy_compacts_same_handler_edges() {
        let mut h = ClassHierarchy::default();
        h.insert_superclass("MyIOEx", "java/io/IOException");
        assert!(catch_type_covers_opt(
            Some("java/lang/Exception"),
            Some("java/io/IOException"),
            Some(&h),
        ));
        assert!(catch_type_covers_opt(
            Some("java/lang/Exception"),
            Some("MyIOEx"),
            Some(&h),
        ));
        assert!(!catch_type_covers_opt(
            Some("java/lang/Exception"),
            Some("java/lang/ThreadDeath"),
            Some(&h),
        ));

        let mut method = IrMethod {
            class_name: "Test".into(),
            method_name: "f".into(),
            descriptor: "()V".into(),
            is_static: true,
            params: vec![],
            return_type: lazarus_classfile::ReturnType::Void,
            blocks: vec![
                IrBlock {
                    id: 0,
                    start_pc: 0,
                    stmts: vec![],
                    terminator: IrTerminator::Return(None),
                    exception_edges: vec![
                        crate::types::BlockExceptionEdge {
                            catch_type: Some("MyIOEx".into()),
                            handler_block: 1,
                        },
                        crate::types::BlockExceptionEdge {
                            catch_type: Some("java/lang/Exception".into()),
                            handler_block: 1,
                        },
                    ],
                    is_handler_entry: false,
                    handler_catch_type: None,
                },
                IrBlock {
                    id: 1,
                    start_pc: 1,
                    stmts: vec![],
                    terminator: IrTerminator::Return(None),
                    exception_edges: vec![],
                    is_handler_entry: true,
                    handler_catch_type: Some("java/lang/Exception".into()),
                },
            ],
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        };
        assert!(strip_shadowed_exception_edges(&mut method, &h));
        assert_eq!(method.blocks[0].exception_edges.len(), 1);
        assert_eq!(
            method.blocks[0].exception_edges[0].catch_type.as_deref(),
            Some("java/lang/Exception")
        );
    }

    #[test]
    fn simplify_int_obfuscations_folds_nested_mul_inverses_and_add_sub_consts() {
        use crate::types::{BinOp, TypeBucket};
        let a = IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        );
        let b = IrExpr::Local(
            LocalVar {
                slot: 2,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        );
        let bin = |op, l, r| IrExpr::BinOp {
            op,
            lhs: Box::new(l),
            rhs: Box::new(r),
            ty: IrType::Int,
        };
        // (a * 448800547) * (1068908683 * b) where 448800547 * 1068908683 == 1 (mod 2^32)
        let nested_mul = bin(
            BinOp::IMul,
            bin(BinOp::IMul, a.clone(), IrExpr::IntConst(448800547)),
            bin(BinOp::IMul, IrExpr::IntConst(1068908683), b.clone()),
        );
        // 20 + a - (-1) -> a + 21
        let add_sub = bin(
            BinOp::ISub,
            bin(BinOp::IAdd, IrExpr::IntConst(20), a.clone()),
            IrExpr::IntConst(-1),
        );
        // (-1) - b + a -> a - b - 1
        let neg_one_lead = bin(
            BinOp::IAdd,
            bin(BinOp::ISub, IrExpr::IntConst(-1), b.clone()),
            a.clone(),
        );
        // ((a * -1818683491) - b) * -84597067 -> a - b * -84597067
        let distrib = bin(
            BinOp::IMul,
            bin(
                BinOp::ISub,
                bin(BinOp::IMul, a.clone(), IrExpr::IntConst(-1818683491)),
                b.clone(),
            ),
            IrExpr::IntConst(-84597067),
        );
        let mut method = IrMethod {
            class_name: "T".into(),
            method_name: "f".into(),
            descriptor: "(II)I".into(),
            is_static: true,
            params: vec![],
            return_type: lazarus_classfile::ReturnType::Type(lazarus_classfile::FieldType::Base(
                lazarus_classfile::BaseType::Int,
            )),
            blocks: vec![IrBlock {
                id: 0,
                start_pc: 0,
                stmts: vec![
                    IrStmt::Expr(nested_mul),
                    IrStmt::Expr(add_sub),
                    IrStmt::Expr(neg_one_lead),
                ],
                terminator: IrTerminator::Return(Some(distrib)),
                exception_edges: vec![],
                is_handler_entry: false,
                handler_catch_type: None,
            }],
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        };
        assert!(simplify_int_obfuscations(&mut method));
        assert_eq!(
            method.blocks[0].stmts[0],
            IrStmt::Expr(bin(BinOp::IMul, a.clone(), b.clone()))
        );
        assert_eq!(
            method.blocks[0].stmts[1],
            IrStmt::Expr(bin(BinOp::IAdd, a.clone(), IrExpr::IntConst(21)))
        );
        assert_eq!(
            method.blocks[0].stmts[2],
            IrStmt::Expr(bin(
                BinOp::ISub,
                bin(BinOp::ISub, a.clone(), b.clone()),
                IrExpr::IntConst(1)
            ))
        );
        assert_eq!(
            method.blocks[0].terminator,
            IrTerminator::Return(Some(bin(
                BinOp::ISub,
                a,
                bin(BinOp::IMul, b, IrExpr::IntConst(-84597067))
            )))
        );
    }

    #[test]
    fn fold_impossible_equals_guards_handles_demorgan_or_and_and() {
        use crate::types::{ArrayElemType, TypeBucket};
        use lazarus_classfile::MemberRef;
        let arr_elem = IrExpr::ArrayLoad {
            elem: ArrayElemType::Ref("java/lang/Object".into()),
            array: Box::new(IrExpr::Local(
                LocalVar {
                    slot: 0,
                    bucket: TypeBucket::Ref,
                },
                IrType::Array(Box::new(ArrayElemType::Ref("java/lang/Object".into()))),
            )),
            index: Box::new(IrExpr::IntConst(0)),
        };
        let eq_int = |k: i32, op: CmpOp| IrCondition::IntCmp {
            op,
            lhs: IrExpr::Invoke {
                kind: InvokeKind::Virtual,
                method: MemberRef {
                    owner: "java/lang/Object".into(),
                    name: "equals".into(),
                    descriptor: "(Ljava/lang/Object;)Z".into(),
                    is_interface: false,
                },
                receiver: Some(Box::new(arr_elem.clone())),
                args: vec![IrExpr::Invoke {
                    kind: InvokeKind::Static,
                    method: MemberRef {
                        owner: "java/lang/Integer".into(),
                        name: "valueOf".into(),
                        descriptor: "(I)Ljava/lang/Integer;".into(),
                        is_interface: false,
                    },
                    receiver: None,
                    args: vec![IrExpr::IntConst(k)],
                    ret_ty: IrType::Ref("java/lang/Integer".into()),
                }],
                ret_ty: IrType::Int,
            },
            rhs: IrExpr::IntConst(0),
        };
        // De Morgan inverted: if (arr[0].equals(4) == 0 || arr[0].equals(1) == 0) goto 2 else goto 1
        let mut method = IrMethod {
            class_name: "T".into(),
            method_name: "g".into(),
            descriptor: "([Ljava/lang/Object;)V".into(),
            is_static: true,
            params: vec![],
            return_type: lazarus_classfile::ReturnType::Void,
            blocks: vec![
                IrBlock {
                    id: 0,
                    start_pc: 0,
                    stmts: vec![],
                    terminator: IrTerminator::CondBranch {
                        cond: IrCondition::Or(
                            Box::new(eq_int(4, CmpOp::Eq)),
                            Box::new(eq_int(1, CmpOp::Eq)),
                        ),
                        true_target: 2,
                        false_target: 1,
                    },
                    exception_edges: vec![],
                    is_handler_entry: false,
                    handler_catch_type: None,
                },
                IrBlock {
                    id: 1,
                    start_pc: 1,
                    stmts: vec![],
                    terminator: IrTerminator::Goto(2),
                    exception_edges: vec![],
                    is_handler_entry: false,
                    handler_catch_type: None,
                },
                IrBlock {
                    id: 2,
                    start_pc: 2,
                    stmts: vec![],
                    terminator: IrTerminator::Return(None),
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
        assert!(fold_impossible_equals_guards(&mut method));
        assert_eq!(method.blocks[0].terminator, IrTerminator::Goto(2));
    }
}

#[cfg(test)]
mod flow_flag_tests {
    use super::*;
    use lazarus_classfile::{AccessFlags, ConstantPool, FieldInfo, MemberRef, ReturnType};

    use crate::types::{BlockExceptionEdge, TypeBucket};

    fn class(name: &str, flag: &str) -> ClassFile {
        ClassFile {
            minor_version: 0,
            major_version: 49,
            constant_pool: ConstantPool {
                entries: Vec::new(),
            },
            access_flags: AccessFlags(AccessFlags::PUBLIC),
            this_class: name.to_string(),
            super_class: Some("java/lang/Object".to_string()),
            interfaces: Vec::new(),
            fields: vec![FieldInfo {
                access_flags: AccessFlags(AccessFlags::STATIC),
                name: flag.to_string(),
                descriptor: "Z".to_string(),
                constant_value: None,
                signature: None,
            }],
            methods: Vec::new(),
            source_file: None,
            signature: None,
            inner_classes: Vec::new(),
        }
    }

    fn flag(owner: &str, name: &str) -> MemberRef {
        MemberRef {
            owner: owner.to_string(),
            name: name.to_string(),
            descriptor: "Z".to_string(),
            is_interface: false,
        }
    }

    fn read(owner: &str, name: &str) -> IrExpr {
        IrExpr::GetStatic {
            field: flag(owner, name),
            ty: IrType::Int,
        }
    }

    fn local(slot: u16) -> IrExpr {
        IrExpr::Local(
            LocalVar {
                slot,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        )
    }

    const REG: StackReg = StackReg {
        slot: 0,
        bucket: TypeBucket::Int,
    };

    fn push(value: IrExpr) -> IrStmt {
        IrStmt::AssignStackReg {
            reg: REG,
            ty: IrType::Int,
            value,
        }
    }

    fn if_zero(value: IrExpr, zero: u32, other: u32) -> IrTerminator {
        IrTerminator::CondBranch {
            cond: IrCondition::IntCmp {
                op: CmpOp::Eq,
                lhs: value,
                rhs: IrExpr::IntConst(0),
            },
            true_target: zero,
            false_target: other,
        }
    }

    /// A block inside a `RuntimeException` range handled by block `handler`.
    fn block(
        id: u32,
        stmts: Vec<IrStmt>,
        terminator: IrTerminator,
        handler: Option<u32>,
    ) -> IrBlock {
        IrBlock {
            id,
            start_pc: id,
            stmts,
            terminator,
            exception_edges: handler
                .map(|h| BlockExceptionEdge {
                    catch_type: Some("java/lang/RuntimeException".to_string()),
                    handler_block: h,
                })
                .into_iter()
                .collect(),
            is_handler_entry: false,
            handler_catch_type: None,
        }
    }

    fn method(class: &str, blocks: Vec<IrBlock>) -> IrMethod {
        IrMethod {
            class_name: class.to_string(),
            method_name: "a".to_string(),
            descriptor: "(I)V".to_string(),
            is_static: true,
            params: Vec::new(),
            return_type: ReturnType::Void,
            blocks,
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        }
    }

    fn handler(id: u32) -> IrBlock {
        let mut b = block(
            id,
            Vec::new(),
            IrTerminator::Throw(IrExpr::StackReg(
                StackReg {
                    slot: 0,
                    bucket: TypeBucket::Ref,
                },
                IrType::Ref("java/lang/RuntimeException".to_string()),
            )),
            None,
        );
        b.is_handler_entry = true;
        b
    }

    /// `int f = client.ub; ... if (f != 0) m.O = <anything>;` where an exception range starts
    /// between `iload f` and `ifeq`, so the test reads `f` from a stack register; `guard`, when
    /// given, replaces that stack register's write.
    fn toggles_o(guard: Option<Vec<IrBlock>>) -> IrMethod {
        let f = LocalVar {
            slot: 32,
            bucket: TypeBucket::Int,
        };
        let entry = block(
            0,
            vec![IrStmt::AssignLocal {
                dst: f,
                value: read("client", "ub"),
            }],
            IrTerminator::Goto(1),
            None,
        );
        let mut blocks = vec![entry];
        match guard {
            Some(guard) => blocks.extend(guard),
            None => blocks.push(block(
                1,
                vec![push(local(32))],
                IrTerminator::Goto(2),
                Some(9),
            )),
        }
        blocks.extend([
            block(
                2,
                Vec::new(),
                if_zero(IrExpr::StackReg(REG, IrType::Int), 4, 3),
                Some(9),
            ),
            block(
                3,
                vec![IrStmt::PutStatic {
                    field: flag("m", "O"),
                    value: local(5),
                }],
                IrTerminator::Goto(4),
                Some(9),
            ),
            block(4, Vec::new(), IrTerminator::Return(None), None),
            handler(9),
        ]);
        method("bf", blocks)
    }

    /// `if (m.O) client.ub = <anything>;`
    fn sets_ub() -> IrMethod {
        method(
            "ur",
            vec![
                block(0, Vec::new(), if_zero(read("m", "O"), 2, 1), None),
                block(
                    1,
                    vec![IrStmt::PutStatic {
                        field: flag("client", "ub"),
                        value: local(3),
                    }],
                    IrTerminator::Goto(2),
                    None,
                ),
                block(2, Vec::new(), IrTerminator::Return(None), None),
            ],
        )
    }

    fn flags(methods: &[IrMethod]) -> BTreeSet<StaticFieldKey> {
        find_zkm_flow_flags(&[class("client", "ub"), class("m", "O")], methods)
    }

    fn key(owner: &str, name: &str) -> StaticFieldKey {
        (owner.to_string(), name.to_string(), "Z".to_string())
    }

    #[test]
    fn a_flag_test_split_across_an_exception_range_still_sees_the_flag() {
        let found = flags(&[toggles_o(None), sets_ub()]);
        assert_eq!(found, BTreeSet::from([key("client", "ub"), key("m", "O")]));

        let mut m = toggles_o(None);
        fold_zkm_flow_flags(&mut m, &found);
        assert!(
            m.blocks.iter().all(|b| b.id != 3),
            "the write to m.O stays: {:?}",
            m.blocks.iter().map(|b| b.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_stack_register_written_on_two_paths_is_not_traced() {
        // `push(f)` on one path, `push(1)` on the other: the merged register may be 1.
        let guard = vec![
            block(1, Vec::new(), if_zero(local(7), 5, 6), None),
            block(5, vec![push(local(32))], IrTerminator::Goto(2), None),
            block(
                6,
                vec![push(IrExpr::IntConst(1))],
                IrTerminator::Goto(2),
                None,
            ),
        ];
        assert!(flags(&[toggles_o(Some(guard)), sets_ub()]).is_empty());
    }

    #[test]
    fn a_flag_copied_after_a_branch_still_folds() {
        // `if (x == null) ...; int f = client.ub; if (f != 0) m.O = <anything>;` (706's `fk.a`)
        let f = LocalVar {
            slot: 32,
            bucket: TypeBucket::Int,
        };
        let mut m = method(
            "fk",
            vec![
                block(0, Vec::new(), if_zero(local(9), 1, 2), None),
                block(1, Vec::new(), IrTerminator::Goto(3), None),
                block(2, Vec::new(), IrTerminator::Goto(3), None),
                block(
                    3,
                    vec![IrStmt::AssignLocal {
                        dst: f,
                        value: read("client", "ub"),
                    }],
                    if_zero(local(32), 5, 4),
                    None,
                ),
                block(
                    4,
                    vec![IrStmt::PutStatic {
                        field: flag("m", "O"),
                        value: local(5),
                    }],
                    IrTerminator::Goto(5),
                    None,
                ),
                block(5, Vec::new(), IrTerminator::Return(None), None),
            ],
        );
        fold_zkm_flow_flags(&mut m, &BTreeSet::from([key("client", "ub")]));
        assert!(
            m.blocks.iter().all(|b| b.id != 4),
            "the flag's branch stays: {:?}",
            m.blocks.iter().map(|b| b.id).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_handler_entry_does_not_trace_its_stack_register() {
        // Block 2 is also block 1's handler: its register then holds the exception, not `f`.
        let mut m = toggles_o(None);
        m.blocks[1].exception_edges[0].handler_block = 2;
        assert!(flags(&[m, sets_ub()]).is_empty());
    }
}
