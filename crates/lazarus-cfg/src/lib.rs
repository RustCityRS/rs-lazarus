use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use lazarus_ir::{
    BlockExceptionEdge, ClassHierarchy, CmpOp, IrBlock, IrCondition, IrExpr, IrMethod, IrStmt,
    IrTerminator, LocalVar, StackReg, catch_type_covers_opt,
};
use serde::{Deserialize, Serialize};

mod switches;
mod try_exits;
use try_exits::TryExitScope;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DispatchCase {
    pub block_id: u32,
    pub stmts: Vec<IrStmt>,
    pub terminator: IrTerminator,
    pub exception_edges: Vec<BlockExceptionEdge>,
    pub is_handler_entry: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructuredCatch {
    /// JVM internal class name of caught exception, or `None` for catch-all.
    pub catch_type: Option<String>,
    pub body: Vec<StructuredStmt>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StructuredStmt {
    Ir(IrStmt),
    If {
        cond: IrCondition,
        then_body: Vec<StructuredStmt>,
        else_body: Vec<StructuredStmt>,
    },
    While {
        cond: IrCondition,
        body: Vec<StructuredStmt>,
    },
    For {
        init: Option<Box<IrStmt>>,
        cond: IrCondition,
        step: Option<Box<IrStmt>>,
        body: Vec<StructuredStmt>,
    },
    DoWhile {
        body: Vec<StructuredStmt>,
        cond: IrCondition,
    },
    Loop {
        body: Vec<StructuredStmt>,
    },
    Switch {
        expr: IrExpr,
        cases: Vec<(Vec<i32>, Vec<StructuredStmt>)>,
        default: Vec<StructuredStmt>,
    },
    TryCatch {
        try_body: Vec<StructuredStmt>,
        catches: Vec<StructuredCatch>,
    },
    Labeled {
        label: u32,
        body: Box<StructuredStmt>,
    },
    /// Sequential block `{ ... }` (used as the target of a `Labeled` early-exit block).
    Block(Vec<StructuredStmt>),
    Break,
    BreakLabel(u32),
    Continue,
    ContinueLabel(u32),
    Return(Option<IrExpr>),
    ReturnBool(IrCondition),
    Throw(IrExpr),
    /// Sound state-machine dispatcher fallback for irreducible CFGs or overlapping exception tables.
    Dispatch {
        entry_block: u32,
        cases: Vec<DispatchCase>,
    },
}

thread_local! {
    static STRUCT_DEBUG: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Reports where structuring gave up, for `LAZARUS_STRUCT_DEBUG=<class>.<method>` or `*`.
fn struct_debug_fail(line: u32) {
    STRUCT_DEBUG.with(|d| {
        if let Some(name) = d.borrow().as_deref() {
            eprintln!("[struct] {name} gave up at lazarus-cfg/src/lib.rs:{line}");
        }
    });
}

fn struct_debug_fail_detail(line: u32, detail: &str) {
    STRUCT_DEBUG.with(|d| {
        if let Some(name) = d.borrow().as_deref() {
            eprintln!("[struct] {name} gave up at lazarus-cfg/src/lib.rs:{line} ({detail})");
        }
    });
}

/// Structure an `IrMethod`'s CFG into high-level control-flow statements (`if`/`else`, `while`,
/// `do-while`, `switch`, and `try`/`catch`). Falls back to a sound `$pc` switch-loop dispatcher
/// only for genuinely irreducible CFGs or complex overlapping exception ranges.
pub fn structure_method(method: &IrMethod) -> Vec<StructuredStmt> {
    structure_method_with_options(method, None, None)
}

/// A config decoder's opcode parameter selects fields in a cache record. Emit comparisons
/// for that parameter even when the record format has many tags.
pub fn structure_method_with_config_opcode(
    method: &IrMethod,
    config_opcode: Option<LocalVar>,
) -> Vec<StructuredStmt> {
    structure_method_with_options(method, config_opcode, None)
}

/// Structure an `IrMethod`'s CFG using optional config-opcode hints and class hierarchy for
/// exact exception-subclass nesting (e.g. `catch (Exception)` nested inside `catch (MyIOEx)`).
pub fn structure_method_with_options(
    method: &IrMethod,
    config_opcode: Option<LocalVar>,
    hierarchy: Option<&ClassHierarchy>,
) -> Vec<StructuredStmt> {
    if method.blocks.is_empty() {
        return Vec::new();
    }
    let full_name = format!("{}.{}", method.class_name, method.method_name);
    let debug = std::env::var("LAZARUS_STRUCT_DEBUG")
        .ok()
        .and_then(|m| (m == "*" || m == full_name).then_some(full_name));
    STRUCT_DEBUG.with(|d| *d.borrow_mut() = debug);

    let has_exceptions = method
        .blocks
        .iter()
        .any(|b| !b.exception_edges.is_empty() || b.is_handler_entry);

    // Fast path: single basic block without exception handlers
    if method.blocks.len() == 1 && !has_exceptions {
        let b = &method.blocks[0];
        let mut out: Vec<StructuredStmt> =
            b.stmts.iter().cloned().map(StructuredStmt::Ir).collect();
        match &b.terminator {
            IrTerminator::Return(v) => out.push(StructuredStmt::Return(v.clone())),
            IrTerminator::Throw(e) => out.push(StructuredStmt::Throw(e.clone())),
            IrTerminator::Goto(t) if *t == b.id => {
                return vec![StructuredStmt::Loop { body: out }];
            }
            IrTerminator::Switch {
                expr,
                cases,
                default_target,
            } if *default_target == b.id && cases.iter().all(|(_, target)| *target == b.id) => {
                // Even a switch whose only target is itself evaluates its selector on each trip.
                out.push(StructuredStmt::Ir(IrStmt::Expr(expr.clone())));
                return vec![StructuredStmt::Loop { body: out }];
            }
            _ => {}
        }
        return out;
    }

    if let Some(mut structured) = try_structure_reducible(method, config_opcode, hierarchy) {
        polish_structured(&mut structured);
        return structured;
    }

    build_dispatch(method)
}

fn build_dispatch(method: &IrMethod) -> Vec<StructuredStmt> {
    let entry_block = method.blocks[0].id;
    let cases = method
        .blocks
        .iter()
        .map(|b| DispatchCase {
            block_id: b.id,
            stmts: b.stmts.clone(),
            terminator: b.terminator.clone(),
            exception_edges: b.exception_edges.clone(),
            is_handler_entry: b.is_handler_entry,
        })
        .collect();

    vec![StructuredStmt::Dispatch { entry_block, cases }]
}

/// Attempt to cleanly structure a reducible CFG (including cleanly nested `try`/`catch` regions)
/// into `if`/`else`, `while`, `do-while`, `switch`, and `try`/`catch`.
fn try_structure_reducible(
    method: &IrMethod,
    config_opcode: Option<LocalVar>,
    hierarchy: Option<&ClassHierarchy>,
) -> Option<Vec<StructuredStmt>> {
    let block_map: HashMap<u32, &IrBlock> = method.blocks.iter().map(|b| (b.id, b)).collect();
    let entry = method.blocks[0].id;

    // Normalize nested catch-all exception tables: when a `synchronized` (or `finally`) block is
    // nested inside an outer `try { ... } catch`, `javac` often omits the outer handler from the
    // inner block's table because the inner catch-all handler itself sits inside the outer `try`.
    // Appending the catch-all handler's own exception edges after the inner catch-all edge is
    // 100% semantically identical (a catch-all catches everything before any later edge can run)
    // and makes the lexical nesting suffix explicit for `structure_try_catch`.
    let mut norm_ex_edges: HashMap<u32, Vec<BlockExceptionEdge>> = method
        .blocks
        .iter()
        .map(|b| (b.id, b.exception_edges.clone()))
        .collect();
    for _ in 0..8 {
        let mut changed = false;
        let snapshot = norm_ex_edges.clone();
        // An empty/non-throwing catch handler (`catch (Throwable) {}` -> `Goto(next)`) cannot
        // throw itself, so javac often omits the enclosing outer `try` handler from it. Inheriting
        // `next`'s exception edges exposes the lexical nesting for the inner `try` block too.
        for b in &method.blocks {
            if b.is_handler_entry
                && block_cannot_throw(b)
                && let IrTerminator::Goto(next) = b.terminator
                && next != b.id
                && let Some(cur_edges) = snapshot.get(&b.id)
                && let Some(next_edges) = snapshot.get(&next)
                && next_edges.len() > cur_edges.len()
                && is_edge_suffix(cur_edges, next_edges)
                && !next_edges.iter().any(|e| e.handler_block == b.id)
            {
                norm_ex_edges.insert(b.id, next_edges.clone());
                changed = true;
            }
        }
        let snapshot = norm_ex_edges.clone();
        for (id, edges) in norm_ex_edges.iter_mut() {
            if let Some(last) = edges.last().cloned()
                && let Some(outer) = snapshot.get(&last.handler_block)
                && !outer.is_empty()
            {
                let mut to_add = Vec::new();
                for oe in outer {
                    if oe.handler_block == *id || edges.iter().any(|be| be == oe) {
                        continue;
                    }
                    // Only append `oe` when `last` itself covers `oe.catch_type`; otherwise the
                    // enclosing `try` (at `last`) did not inherit `oe`, so appending it here
                    // would break the lexical suffix match with the enclosing `try`.
                    if cfg_catch_covers(
                        last.catch_type.as_deref(),
                        oe.catch_type.as_deref(),
                        hierarchy,
                    ) {
                        to_add.push(oe.clone());
                    }
                }
                if !to_add.is_empty() {
                    edges.extend(to_add);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }

    // Build full CFG (including exception edges for dominators & post-dominators) and normal CFG
    let mut full_succs: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut full_preds: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut norm_succs: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut norm_preds: HashMap<u32, Vec<u32>> = HashMap::new();

    for b in &method.blocks {
        let ns = b.terminator.successors();
        let mut fs = ns.clone();
        for &t in &ns {
            norm_preds.entry(t).or_default().push(b.id);
        }
        for e in &b.exception_edges {
            if !fs.contains(&e.handler_block) {
                fs.push(e.handler_block);
            }
        }
        for &t in &fs {
            full_preds.entry(t).or_default().push(b.id);
        }
        norm_succs.insert(b.id, ns);
        full_succs.insert(b.id, fs);
    }

    let rpo = compute_rpo(entry, &full_succs);
    let rpo_set: HashSet<u32> = rpo.iter().copied().collect();
    let doms = compute_dominators(entry, &rpo, &full_preds, &rpo_set);

    // Find natural loop back-edges on normal control flow (u -> h where h dominates u)
    let mut back_edges: HashMap<u32, Vec<u32>> = HashMap::new();
    for &u in &rpo {
        if let Some(s_list) = norm_succs.get(&u) {
            for &v in s_list {
                if dominates(&doms, v, u) {
                    back_edges.entry(v).or_default().push(u);
                }
            }
        }
    }

    // Verify reducibility on full CFG
    if has_non_backedge_cycle(&rpo, &full_succs, &doms) {
        {
            struct_debug_fail(214);
            return None;
        }
    }

    // Compute post-dominators separately on normal CFG (for `if`/`switch`/loop merges inside
    // `try` blocks) and full CFG (for `try`/`catch` post-merge).
    let norm_post_doms = compute_post_dominators(&rpo, &norm_succs);
    let full_post_doms = compute_post_dominators(&rpo, &full_succs);

    // Build natural loop bodies for each loop header (using normal preds + exception handlers inside loop)
    let mut loop_bodies: HashMap<u32, BTreeSet<u32>> = HashMap::new();
    for (&header, latches) in &back_edges {
        let mut body = BTreeSet::new();
        body.insert(header);
        let mut stack: Vec<u32> = latches.clone();
        while let Some(n) = stack.pop() {
            if body.insert(n)
                && let Some(ps) = full_preds.get(&n)
            {
                for &p in ps {
                    if rpo_set.contains(&p) {
                        stack.push(p);
                    }
                }
            }
        }
        loop_bodies.insert(header, body);
    }

    // Identify pure terminal blocks (reachable subgraph only ends in Return/Throw and never loops)
    let terminal_only = compute_terminal_only_blocks(&rpo, &full_succs, &block_map);

    let ctx = StructCtx {
        config_opcode,
        hierarchy,
        block_map: &block_map,
        norm_ex_edges: &norm_ex_edges,
        norm_succs: &norm_succs,
        doms: &doms,
        norm_post_doms: &norm_post_doms,
        full_post_doms: &full_post_doms,
        back_edges: &back_edges,
        loop_bodies: &loop_bodies,
        terminal_only: &terminal_only,
        next_label: Cell::new(0),
        used_labels: RefCell::new(HashSet::new()),
        try_exits: RefCell::new(Vec::new()),
        break_targets: RefCell::new(Vec::new()),
        next_temp: Cell::new(None),
        node_budget: Cell::new((method.blocks.len() * 24).max(2048)),
    };

    let mut visited = HashSet::new();
    let stmts = ctx.structure_region(entry, None, &[], &[], &mut visited, 0)?;
    Some(stmts)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreBreakOutcome {
    /// At least one path reaches `target` (and all other paths exit cleanly); inner loops allowed.
    ReachesTarget,
    /// Returns, throws, or leaves for an enclosing loop without continuing at `target`.
    EarlyExit,
    /// Cannot be treated as a pre-break tail for `target`.
    Invalid,
}

#[derive(Clone, Copy, Debug)]
struct LoopFrame {
    label: u32,
    header: u32,
    exit: Option<u32>,
    /// Optional single straight-line latch block (`i = i + 1; goto header;`) for `for`-loop
    /// outer `continue` targets from inner loops.
    latch: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
struct BreakScope {
    target: u32,
    label: u32,
}

struct StructCtx<'a> {
    config_opcode: Option<LocalVar>,
    hierarchy: Option<&'a ClassHierarchy>,
    block_map: &'a HashMap<u32, &'a IrBlock>,
    norm_ex_edges: &'a HashMap<u32, Vec<BlockExceptionEdge>>,
    norm_succs: &'a HashMap<u32, Vec<u32>>,
    doms: &'a HashMap<u32, u32>,
    norm_post_doms: &'a HashMap<u32, Option<u32>>,
    full_post_doms: &'a HashMap<u32, Option<u32>>,
    back_edges: &'a HashMap<u32, Vec<u32>>,
    loop_bodies: &'a HashMap<u32, BTreeSet<u32>>,
    terminal_only: &'a HashSet<u32>,
    next_label: Cell<u32>,
    used_labels: RefCell<HashSet<u32>>,
    try_exits: RefCell<Vec<TryExitScope>>,
    break_targets: RefCell<Vec<BreakScope>>,
    next_temp: Cell<Option<u32>>,
    node_budget: Cell<usize>,
}

impl<'a> StructCtx<'a> {
    fn ex_edges(&self, id: u32) -> &[BlockExceptionEdge] {
        self.norm_ex_edges
            .get(&id)
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    fn alloc_label(&self) -> u32 {
        let id = self.next_label.get();
        self.next_label.set(id + 1);
        id
    }

    /// Reserve a temporary after those used by the bytecode and previous structured regions.
    fn alloc_temp(&self) -> Option<u32> {
        let id = match self.next_temp.get() {
            Some(id) => id,
            None => self
                .block_map
                .values()
                .flat_map(|b| &b.stmts)
                .filter_map(|s| match s {
                    IrStmt::AssignTemp { id, .. } => Some(*id),
                    _ => None,
                })
                .max()
                .unwrap_or(0)
                .checked_add(1)?,
        };
        self.next_temp.set(Some(id.checked_add(1)?));
        Some(id)
    }

    fn is_break_target(&self, target: u32) -> bool {
        self.break_targets
            .borrow()
            .iter()
            .any(|b| b.target == target)
    }

    fn is_jump_target(&self, target: u32, loop_stack: &[LoopFrame]) -> bool {
        let last_idx = loop_stack.len().saturating_sub(1);
        self.is_try_exit(target)
            || self.is_break_target(target)
            || loop_stack.iter().enumerate().any(|(i, f)| {
                f.header == target
                    || f.exit == Some(target)
                    || (i < last_idx && f.latch == Some(target))
            })
    }

    /// A new child loop can jump to any enclosing loop's latch or leave a protected region.
    fn is_enclosing_jump_target(&self, target: u32, loop_stack: &[LoopFrame]) -> bool {
        self.is_try_exit(target)
            || self.is_break_target(target)
            || loop_stack
                .iter()
                .any(|f| f.header == target || f.exit == Some(target) || f.latch == Some(target))
    }

    /// Jump out of a protected region or to a loop's header, exit, or latch.
    fn region_jump(
        &self,
        target: u32,
        loop_stack: &[LoopFrame],
        allow_innermost_header: bool,
    ) -> Option<Vec<StructuredStmt>> {
        if let Some(jump) = self.try_exit_jump(target) {
            return Some(jump);
        }
        if let Some(label) = self
            .break_targets
            .borrow()
            .iter()
            .rev()
            .find_map(|b| (b.target == target).then_some(b.label))
        {
            self.used_labels.borrow_mut().insert(label);
            return Some(vec![StructuredStmt::BreakLabel(label)]);
        }
        let last_idx = loop_stack.len().checked_sub(1)?;
        let protected_depth = self.try_exits.borrow().last().map_or(0, |s| s.loop_depth);
        for (i, frame) in loop_stack.iter().enumerate().rev() {
            if frame.header == target {
                if i == last_idx && !allow_innermost_header {
                    return None;
                }
                if i == last_idx && i >= protected_depth {
                    return Some(vec![StructuredStmt::Continue]);
                }
                self.used_labels.borrow_mut().insert(frame.label);
                return Some(vec![StructuredStmt::ContinueLabel(frame.label)]);
            }
            if frame.exit == Some(target) {
                if i == last_idx && i >= protected_depth {
                    return Some(vec![StructuredStmt::Break]);
                }
                self.used_labels.borrow_mut().insert(frame.label);
                return Some(vec![StructuredStmt::BreakLabel(frame.label)]);
            }
            if i < last_idx
                && frame.latch == Some(target)
                && let Some(lb) = self.block_map.get(&target)
            {
                self.used_labels.borrow_mut().insert(frame.label);
                let mut stmts: Vec<StructuredStmt> = lb
                    .stmts
                    .iter()
                    .map(|s| StructuredStmt::Ir(s.clone()))
                    .collect();
                stmts.push(StructuredStmt::ContinueLabel(frame.label));
                return Some(stmts);
            }
        }
        None
    }

    /// A short straight run of blocks that cannot throw (releasing a monitor, variable copies)
    /// ending in a `continue`/`break` of an enclosing loop or in a `return` of a variable: how a
    /// `synchronized` body's `continue`/`break`/`return` leaves once the lock is released. Nothing
    /// in it can throw, so it can be emitted inside the `try` it leaves (as `javac` covers it
    /// anyway) without changing which handler sees an exception.
    fn is_jump_tail(&self, start: u32, loop_stack: &[LoopFrame]) -> bool {
        let mut cur = start;
        for _ in 0..4 {
            let Some(b) = self.block_map.get(&cur) else {
                return false;
            };
            if !block_cannot_throw(b) {
                return false;
            }
            let IrTerminator::Goto(t) = b.terminator else {
                // `block_cannot_throw` only admits `return` here.
                return true;
            };
            if self.is_break_target(t) {
                return true;
            }
            for (i, f) in loop_stack.iter().enumerate().rev() {
                if f.header == t || f.exit == Some(t) {
                    return true;
                }
                if i + 1 < loop_stack.len() && f.latch == Some(t) {
                    // `continue outer` re-runs the latch's statements here: they must not throw either.
                    return self
                        .block_map
                        .get(&t)
                        .is_some_and(|l| block_cannot_throw(l));
                }
            }
            cur = t;
        }
        false
    }

    fn normal_merge(&self, cur: u32, active_ex_edges: &[BlockExceptionEdge]) -> Option<u32> {
        self.norm_post_doms
            .get(&cur)
            .copied()
            .flatten()
            .or_else(|| {
                self.full_post_doms
                    .get(&cur)
                    .copied()
                    .flatten()
                    .filter(|&m| self.ex_edges(m) == active_ex_edges)
            })
    }

    /// Finds the tightest sound merge block `M` for a `CondBranch (true_target, false_target)`.
    ///
    /// Classic post-dominance misses local merges whenever one branch has an early `continue`,
    /// `break`, `return`, or `throw` (causing exponential duplication of the post-branch tail).
    /// A candidate `M` is sound iff every path from `true_target` and `false_target` either
    /// reaches `M` or exits via `return`/`throw`/`break`/`continue`.
    fn find_branch_merge(
        &self,
        cur: u32,
        true_target: u32,
        false_target: u32,
        stop_at: Option<u32>,
        loop_stack: &[LoopFrame],
        active_ex_edges: &[BlockExceptionEdge],
    ) -> Option<u32> {
        let pdom = self.normal_merge(cur, active_ex_edges);
        let reach_t =
            self.bfs_branch_reach(true_target, stop_at, pdom, loop_stack, active_ex_edges);
        let reach_f =
            self.bfs_branch_reach(false_target, stop_at, pdom, loop_stack, active_ex_edges);

        let mut common: Vec<(usize, u32)> = Vec::new();
        for (&b, &dt) in &reach_t {
            if b == cur || self.is_jump_target(b, loop_stack) || self.terminal_only.contains(&b) {
                continue;
            }
            if let Some(&df) = reach_f.get(&b) {
                if self.ex_edges(b) == active_ex_edges {
                    common.push((dt + df, b));
                }
            }
        }
        common.sort_unstable();

        for (_, cand) in common {
            if self.all_paths_reach_or_exit(true_target, cand, stop_at, loop_stack, active_ex_edges)
                && self.all_paths_reach_or_exit(
                    false_target,
                    cand,
                    stop_at,
                    loop_stack,
                    active_ex_edges,
                )
            {
                return Some(cand);
            }
        }

        // If no interior merge exists, check whether `stop_at` itself is a sound merge (e.g. one
        // branch hits `stop_at` while the other does an early `continue`/`break`/`return`). This
        // prevents `pdom` (which may lie past `stop_at`, such as the enclosing loop header) from
        // blowing past `stop_at` and duplicating the post-`stop_at` tail!
        if let Some(s) = stop_at
            && (reach_t.contains_key(&s) || reach_f.contains_key(&s))
            && self.all_paths_reach_or_exit(true_target, s, stop_at, loop_stack, active_ex_edges)
            && self.all_paths_reach_or_exit(false_target, s, stop_at, loop_stack, active_ex_edges)
        {
            return Some(s);
        }

        pdom
    }

    fn bfs_branch_reach(
        &self,
        start: u32,
        stop_at: Option<u32>,
        pdom: Option<u32>,
        loop_stack: &[LoopFrame],
        active_ex_edges: &[BlockExceptionEdge],
    ) -> HashMap<u32, usize> {
        let mut dist: HashMap<u32, usize> = HashMap::new();
        let mut q: VecDeque<(u32, usize)> = VecDeque::new();
        dist.insert(start, 0);
        q.push_back((start, 0));
        while let Some((u, d)) = q.pop_front() {
            if stop_at == Some(u)
                || pdom == Some(u)
                || self.is_jump_target(u, loop_stack)
                || self.terminal_only.contains(&u)
            {
                continue;
            }
            if !self.block_map.contains_key(&u) {
                continue;
            }
            if !is_edge_suffix(active_ex_edges, self.ex_edges(u))
                && covered_inner_edges(self.ex_edges(u), active_ex_edges, self.hierarchy).is_none()
            {
                continue;
            }
            if let Some(succs) = self.norm_succs.get(&u) {
                for &s in succs {
                    if !dist.contains_key(&s) {
                        dist.insert(s, d + 1);
                        q.push_back((s, d + 1));
                    }
                }
            }
        }
        dist
    }

    fn all_paths_reach_or_exit(
        &self,
        start: u32,
        merge: u32,
        stop_at: Option<u32>,
        loop_stack: &[LoopFrame],
        active_ex_edges: &[BlockExceptionEdge],
    ) -> bool {
        let mut visited: HashSet<u32> = HashSet::new();
        let mut stack = vec![start];
        while let Some(u) = stack.pop() {
            if u == merge || self.is_jump_target(u, loop_stack) || self.terminal_only.contains(&u) {
                continue;
            }
            if stop_at == Some(u) {
                return false;
            }
            if !visited.insert(u) {
                continue;
            }
            let Some(b) = self.block_map.get(&u) else {
                return false;
            };
            let b_edges = self.ex_edges(u);
            if !is_edge_suffix(active_ex_edges, b_edges) {
                if let Some(inner) = covered_inner_edges(b_edges, active_ex_edges, self.hierarchy) {
                    for e in inner {
                        stack.push(e.handler_block);
                    }
                } else if self.is_jump_tail(u, loop_stack) {
                    continue;
                } else {
                    return false;
                }
            } else if b_edges.len() > active_ex_edges.len() {
                let extra = &b_edges[..b_edges.len() - active_ex_edges.len()];
                for e in extra {
                    stack.push(e.handler_block);
                }
            }
            match &b.terminator {
                IrTerminator::Return(_) | IrTerminator::Throw(_) | IrTerminator::Unreachable => {}
                _ => {
                    let Some(s_list) = self.norm_succs.get(&u) else {
                        return false;
                    };
                    if s_list.is_empty() {
                        return false;
                    }
                    for &v in s_list {
                        stack.push(v);
                    }
                }
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn structure_region(
        &self,
        start: u32,
        stop_at: Option<u32>,
        loop_stack: &[LoopFrame],
        active_ex_edges: &[BlockExceptionEdge],
        visited: &mut HashSet<u32>,
        depth: usize,
    ) -> Option<Vec<StructuredStmt>> {
        if depth > 512 {
            {
                struct_debug_fail_detail(
                    562,
                    &format!(
                        "start={start} stop={stop_at:?} active={}",
                        active_ex_edges.len()
                    ),
                );
                return None;
            }
        }
        let mut out = Vec::new();
        let mut cur = start;
        let cur_loop_header = loop_stack.last().map(|f| f.header);

        loop {
            if stop_at == Some(cur) {
                break;
            }
            if let Some(jmps) = self.region_jump(cur, loop_stack, !out.is_empty()) {
                out.extend(jmps);
                break;
            }
            if !visited.insert(cur) {
                {
                    struct_debug_fail(577);
                    return None;
                }
            }
            let rem = self.node_budget.get();
            if rem == 0 {
                struct_debug_fail_detail(581, &format!("cur={cur} stop={stop_at:?} depth={depth}"));
                return None;
            }
            self.node_budget.set(rem - 1);

            let block = *self.block_map.get(&cur)?;
            let block_ex_edges = self.ex_edges(cur);

            // If `cur` is BOTH a natural loop header AND enters a nested `try` region, check
            // whether the loop body contains blocks at `active_ex_edges` (e.g. a `catch` handler
            // that loops back to `cur`, as in `while (true) { try { ...; break; } catch { ... } }`).
            // In that case the loop wraps the `try/catch`, so emit the loop first!
            let loop_wraps_try = cur_loop_header != Some(cur)
                && block_ex_edges != active_ex_edges
                && self.loop_bodies.get(&cur).is_some_and(|loop_set| {
                    loop_set
                        .iter()
                        .any(|&n| self.ex_edges(n) == active_ex_edges)
                });

            // 1. Check if `cur` enters a nested `try { ... } catch` region (more exception edges than active)
            if block_ex_edges != active_ex_edges && !loop_wraps_try {
                // If we stepped out of a `try` block straight into a pure terminal Return/Throw
                // block, emit that terminal block directly and finish this branch!
                if !is_edge_suffix(active_ex_edges, block_ex_edges) {
                    if self.terminal_only.contains(&cur) || self.is_jump_tail(cur, loop_stack) {
                        let mut t_vis = HashSet::new();
                        let tail = self.structure_region(
                            cur,
                            stop_at,
                            loop_stack,
                            block_ex_edges,
                            &mut t_vis,
                            depth + 1,
                        )?;
                        out.extend(tail);
                        break;
                    }
                    // If `block_ex_edges` is a suffix of `active_ex_edges` (e.g. `[]` on an empty
                    // `catch (Throwable) {}` `goto` bridge inside an outer `try { ... } catch`),
                    // AND this block cannot throw at all, keep emitting inside `active_ex_edges`.
                    if is_edge_suffix(block_ex_edges, active_ex_edges)
                        && !self.loop_bodies.contains_key(&cur)
                        && block_cannot_throw(block)
                    {
                        // Fall through to normal block emission under `active_ex_edges`.
                    } else if let Some(inner_new) =
                        covered_inner_edges(block_ex_edges, active_ex_edges, self.hierarchy)
                    {
                        // Inner `try` whose `javac` exception table omitted shadowed outer
                        // handlers (e.g. `try { ... } catch (Exception) {}` inside `catch
                        // (IOException)`, or inner `catch (MyEx)` overriding outer `catch (MyEx)`
                        // while sharing a trailing `[ThreadDeath, Throwable]` suffix).
                        let (body, next_block) = self.structure_try_catch(
                            cur,
                            block_ex_edges,
                            inner_new,
                            stop_at,
                            loop_stack,
                            active_ex_edges,
                            depth + 1,
                        )?;
                        out.extend(body);
                        match next_block {
                            Some(n) => {
                                if stop_at == Some(n) {
                                    break;
                                }
                                if let Some(jmps) = self.region_jump(n, loop_stack, true) {
                                    out.extend(jmps);
                                    break;
                                }
                                cur = n;
                                continue;
                            }
                            None => break,
                        }
                    } else {
                        struct_debug_fail_detail(
                            618,
                            &format!("cur={cur} blk={block_ex_edges:?} act={active_ex_edges:?}"),
                        );
                        return None;
                    }
                } else {
                    let new_edges = &block_ex_edges[..block_ex_edges.len() - active_ex_edges.len()];
                    let (body, next_block) = self.structure_try_catch(
                        cur,
                        block_ex_edges,
                        new_edges,
                        stop_at,
                        loop_stack,
                        active_ex_edges,
                        depth + 1,
                    )?;
                    out.extend(body);
                    match next_block {
                        Some(n) => {
                            if stop_at == Some(n) {
                                break;
                            }
                            if let Some(jmps) = self.region_jump(n, loop_stack, true) {
                                out.extend(jmps);
                                break;
                            }
                            cur = n;
                            continue;
                        }
                        None => break,
                    }
                }
            }

            // 2. Check if `cur` is a natural loop header (and not the loop we are already inside)
            if cur_loop_header != Some(cur)
                && let Some(loop_set) = self.loop_bodies.get(&cur)
            {
                // Find loop exits outside `loop_set`; ignore pure Return/Throw terminal exits AND
                // exits that directly target an enclosing outer loop (`break $Ln` / `continue $Ln`,
                // including an enclosing `for` loop's single straight-line latch block).
                let mut non_terminal_exits: BTreeSet<u32> = BTreeSet::new();
                let mut record_exit = |s: u32| {
                    if !loop_set.contains(&s)
                        && !self.terminal_only.contains(&s)
                        // A closed self-loop never continues after the enclosing loop.
                        && !self.block_map.get(&s).is_some_and(|b| {
                            b.exception_edges.is_empty()
                                && matches!(b.terminator, IrTerminator::Goto(t) if t == s)
                        })
                        && !self.is_enclosing_jump_target(s, loop_stack)
                    {
                        non_terminal_exits.insert(s);
                    }
                };
                for &n in loop_set {
                    if let Some(s_list) = self.norm_succs.get(&n) {
                        for &s in s_list {
                            record_exit(s);
                        }
                    }
                    // Also include exits via exception handlers of `try` blocks nested inside
                    // this loop (e.g. `while (...) { try { ... } catch (E) { break; } }`). Use
                    // the handler's normal successors when `is_handler_entry` so `CaughtException`
                    // stays inside the `catch` block if multi-exit dispatch is needed.
                    let n_edges = self.ex_edges(n);
                    let inner_edges: &[BlockExceptionEdge] =
                        if is_edge_suffix(active_ex_edges, n_edges) {
                            &n_edges[..n_edges.len() - active_ex_edges.len()]
                        } else if let Some(inner) =
                            covered_inner_edges(n_edges, active_ex_edges, self.hierarchy)
                        {
                            inner
                        } else {
                            &[]
                        };
                    for e in inner_edges {
                        let h = e.handler_block;
                        if loop_set.contains(&h) || self.terminal_only.contains(&h) {
                            continue;
                        }
                        if self.block_map.get(&h).is_some_and(|b| b.is_handler_entry) {
                            if let Some(h_succs) = self.norm_succs.get(&h) {
                                for &s in h_succs {
                                    record_exit(s);
                                }
                            }
                        } else {
                            record_exit(h);
                        }
                    }
                }
                let mut exit_block = if let Some(latch) =
                    self.exits_to_enclosing_latch(cur, loop_set, loop_stack)
                    && non_terminal_exits.iter().all(|&e| {
                        dominates(self.doms, cur, e)
                            && self.pre_break_converges_to(
                                cur,
                                e,
                                Some(latch),
                                loop_set,
                                active_ex_edges,
                                loop_stack,
                            ) != PreBreakOutcome::Invalid
                    }) {
                    Some(latch)
                } else if non_terminal_exits.len() <= 1 {
                    non_terminal_exits.into_iter().next()
                } else if let Some(resolved) = self.resolve_single_loop_exit(
                    cur,
                    loop_set,
                    &non_terminal_exits,
                    active_ex_edges,
                    loop_stack,
                ) {
                    resolved
                } else {
                    // Multi-exit loop whose exits have distinct continuations (e.g. a loop with
                    // a `break` that skips post-loop cleanup or runs a different branch before
                    // converging at `join`): dispatch exits via a labeled loop + exit selector.
                    let join = self.find_multi_exit_join(
                        cur,
                        loop_set,
                        &non_terminal_exits,
                        stop_at,
                        loop_stack,
                        active_ex_edges,
                    );
                    let (stmts, next_block) = self.structure_loop_exits(
                        cur,
                        non_terminal_exits,
                        join,
                        loop_stack,
                        active_ex_edges,
                        depth,
                    )?;
                    out.extend(stmts);
                    match next_block {
                        Some(n) => {
                            if stop_at == Some(n) {
                                break;
                            }
                            if let Some(jmps) = self.region_jump(n, loop_stack, true) {
                                out.extend(jmps);
                                break;
                            }
                            cur = n;
                            continue;
                        }
                        None => break,
                    }
                };
                // If the single exit block `e` sits inside a deeper nested `try`/`synchronized`
                // region than the loop itself (e.g. `monitorExit(lock); goto after_loop;` on a
                // `break` out of `synchronized` inside a `while` loop), keep `e` inside the inner
                // `try` as a pre-break tail and advance `exit_block` to its post-`try` target!
                while let Some(ex) = exit_block {
                    let ex_edges = self.ex_edges(ex);
                    if ex_edges.len() > active_ex_edges.len()
                        && let Some(ex_blk) = self.block_map.get(&ex)
                        && let IrTerminator::Goto(next) = ex_blk.terminator
                        && !loop_set.contains(&next)
                        && !is_edge_suffix(ex_edges, self.ex_edges(next))
                    {
                        exit_block = if self.terminal_only.contains(&next)
                            || self.is_enclosing_jump_target(next, loop_stack)
                        {
                            None
                        } else {
                            Some(next)
                        };
                    } else {
                        break;
                    }
                }

                // Detect a single straight-line `for`-loop latch block (`i = i + 1; goto header;`)
                // so inner loops that execute `continue outer;` (jumping to the latch) can emit
                // `[latch_stmts..., continue $Ln]` cleanly.
                let latch_block = self.back_edges.get(&cur).and_then(|latches| {
                    if let [l] = latches.as_slice()
                        && *l != cur
                        && !self.loop_bodies.contains_key(l)
                        && let Some(lb) = self.block_map.get(l)
                        && matches!(lb.terminator, IrTerminator::Goto(t) if t == cur)
                        && self.ex_edges(*l) == active_ex_edges
                        && !lb.stmts.is_empty()
                        && lb.stmts.len() <= 4
                    {
                        Some(*l)
                    } else {
                        None
                    }
                });

                let label = self.alloc_label();
                let mut child_loops = loop_stack.to_vec();
                child_loops.push(LoopFrame {
                    label,
                    header: cur,
                    exit: exit_block,
                    latch: latch_block,
                });

                // Clean `while (cond)` when header has empty stmts, same active exception edges,
                // and CondBranch with one branch exiting the loop
                let loop_stmt = if block.stmts.is_empty()
                    && block_ex_edges == active_ex_edges
                    && let IrTerminator::CondBranch {
                        cond,
                        true_target,
                        false_target,
                    } = &block.terminator
                    && ((Some(*false_target) == exit_block && loop_set.contains(true_target))
                        || (Some(*true_target) == exit_block && loop_set.contains(false_target)))
                {
                    let (while_cond, body_entry) = if Some(*false_target) == exit_block {
                        (cond.clone(), *true_target)
                    } else {
                        (cond.clone().invert(), *false_target)
                    };

                    let mut inner_visited = HashSet::new();
                    let body = self.structure_region(
                        body_entry,
                        Some(cur),
                        &child_loops,
                        active_ex_edges,
                        &mut inner_visited,
                        depth + 1,
                    )?;
                    StructuredStmt::While {
                        cond: while_cond,
                        body,
                    }
                } else {
                    // General single-non-terminal-exit loop: `while (true) { ... }` (later polished to `while`/`do-while`)
                    let mut inner_visited = HashSet::new();
                    let body = self.structure_region(
                        cur,
                        None,
                        &child_loops,
                        active_ex_edges,
                        &mut inner_visited,
                        depth + 1,
                    )?;
                    StructuredStmt::Loop { body }
                };

                if self.used_labels.borrow().contains(&label) {
                    out.push(StructuredStmt::Labeled {
                        label,
                        body: Box::new(loop_stmt),
                    });
                } else {
                    out.push(loop_stmt);
                }

                if let Some(ex) = exit_block {
                    cur = ex;
                    continue;
                } else {
                    break;
                }
            }

            // 3. Emit block's statements
            for st in &block.stmts {
                out.push(StructuredStmt::Ir(st.clone()));
            }

            match &block.terminator {
                IrTerminator::Return(v) => {
                    out.push(StructuredStmt::Return(v.clone()));
                    break;
                }
                IrTerminator::Throw(e) => {
                    out.push(StructuredStmt::Throw(e.clone()));
                    break;
                }
                IrTerminator::Unreachable => break,
                IrTerminator::Goto(t) => {
                    if stop_at == Some(*t) {
                        break;
                    }
                    if let Some(jmps) = self.region_jump(*t, loop_stack, true) {
                        out.extend(jmps);
                        break;
                    }
                    cur = *t;
                }
                IrTerminator::CondBranch {
                    cond,
                    true_target,
                    false_target,
                } => {
                    let merge = self.find_branch_merge(
                        cur,
                        *true_target,
                        *false_target,
                        stop_at,
                        loop_stack,
                        active_ex_edges,
                    );
                    // Detect multi-early-exit regions (e.g. inlined `return;` stages jumping to a
                    // shared merge `m` while normal flow continues through a closer shared block
                    // `inner_merge`). Wrapping `cur..m` in a labeled block `$L: { ... break $L; }`
                    // avoids exponential 2^N tail duplication!
                    if let Some(m) = merge
                        && m != *true_target
                        && m != *false_target
                        && !self.is_jump_target(m, loop_stack)
                        && self.ex_edges(m) == active_ex_edges
                        && let Some(inner_merge) = self.find_earlier_merge_with_break(
                            cur,
                            *true_target,
                            *false_target,
                            m,
                            loop_stack,
                            active_ex_edges,
                        )
                    {
                        let label = self.alloc_label();
                        self.break_targets
                            .borrow_mut()
                            .push(BreakScope { target: m, label });
                        let res = (|| -> Option<Vec<StructuredStmt>> {
                            let mut block_stmts = Vec::new();
                            let mut then_vis = HashSet::new();
                            let then_body = if *true_target == inner_merge {
                                Vec::new()
                            } else if let Some(jmps) =
                                self.region_jump(*true_target, loop_stack, true)
                            {
                                jmps
                            } else {
                                self.structure_region(
                                    *true_target,
                                    Some(inner_merge),
                                    loop_stack,
                                    active_ex_edges,
                                    &mut then_vis,
                                    depth + 1,
                                )?
                            };
                            let mut else_vis = HashSet::new();
                            let else_body = if *false_target == inner_merge {
                                Vec::new()
                            } else if let Some(jmps) =
                                self.region_jump(*false_target, loop_stack, true)
                            {
                                jmps
                            } else {
                                self.structure_region(
                                    *false_target,
                                    Some(inner_merge),
                                    loop_stack,
                                    active_ex_edges,
                                    &mut else_vis,
                                    depth + 1,
                                )?
                            };
                            if then_body.is_empty() && !else_body.is_empty() {
                                block_stmts.push(StructuredStmt::If {
                                    cond: cond.clone().invert(),
                                    then_body: else_body,
                                    else_body: Vec::new(),
                                });
                            } else {
                                block_stmts.push(StructuredStmt::If {
                                    cond: cond.clone(),
                                    then_body,
                                    else_body,
                                });
                            }
                            let rest = self.structure_region(
                                inner_merge,
                                Some(m),
                                loop_stack,
                                active_ex_edges,
                                &mut HashSet::new(),
                                depth + 1,
                            )?;
                            block_stmts.extend(rest);
                            Some(block_stmts)
                        })();
                        self.break_targets.borrow_mut().pop();
                        let block_stmts = res?;
                        if self.used_labels.borrow().contains(&label) {
                            out.push(StructuredStmt::Labeled {
                                label,
                                body: Box::new(StructuredStmt::Block(block_stmts)),
                            });
                        } else {
                            out.extend(block_stmts);
                        }
                        if stop_at == Some(m) {
                            break;
                        }
                        if let Some(jmps) = self.region_jump(m, loop_stack, true) {
                            out.extend(jmps);
                            break;
                        }
                        cur = m;
                        continue;
                    }
                    // Don't let `merge` escape past `stop_at` if we're in an inner region
                    let effective_stop = merge.or(stop_at);

                    let mut then_vis = HashSet::new();
                    let then_body = if Some(*true_target) == effective_stop {
                        Vec::new()
                    } else if let Some(jmps) = self.region_jump(*true_target, loop_stack, true) {
                        jmps
                    } else {
                        self.structure_region(
                            *true_target,
                            effective_stop,
                            loop_stack,
                            active_ex_edges,
                            &mut then_vis,
                            depth + 1,
                        )?
                    };

                    let mut else_vis = HashSet::new();
                    let else_body = if Some(*false_target) == effective_stop {
                        Vec::new()
                    } else if let Some(jmps) = self.region_jump(*false_target, loop_stack, true) {
                        jmps
                    } else {
                        self.structure_region(
                            *false_target,
                            effective_stop,
                            loop_stack,
                            active_ex_edges,
                            &mut else_vis,
                            depth + 1,
                        )?
                    };

                    if then_body.is_empty() && !else_body.is_empty() {
                        out.push(StructuredStmt::If {
                            cond: cond.clone().invert(),
                            then_body: else_body,
                            else_body: Vec::new(),
                        });
                    } else {
                        out.push(StructuredStmt::If {
                            cond: cond.clone(),
                            then_body,
                            else_body,
                        });
                    }

                    if let Some(m) = merge {
                        if stop_at == Some(m) {
                            break;
                        }
                        if let Some(jmps) = self.region_jump(m, loop_stack, true) {
                            out.extend(jmps);
                            break;
                        }
                        cur = m;
                    } else {
                        break;
                    }
                }
                IrTerminator::Switch {
                    expr,
                    cases,
                    default_target,
                } => {
                    let merge = self.normal_merge(cur, active_ex_edges);
                    let effective_stop = merge.or(stop_at);

                    let mut target_to_keys: BTreeMap<u32, Vec<i32>> = BTreeMap::new();
                    for &(k, t) in cases {
                        if t != *default_target {
                            target_to_keys.entry(t).or_default().push(k);
                        }
                    }

                    let mut structured_cases = Vec::new();
                    for (t, keys) in target_to_keys {
                        let mut c_vis = HashSet::new();
                        let body = if Some(t) == effective_stop {
                            Vec::new()
                        } else if let Some(jmps) = self.region_jump(t, loop_stack, true) {
                            jmps
                        } else {
                            self.structure_region(
                                t,
                                effective_stop,
                                loop_stack,
                                active_ex_edges,
                                &mut c_vis,
                                depth + 1,
                            )?
                        };
                        structured_cases.push((keys, body));
                    }

                    let mut d_vis = HashSet::new();
                    let default_body = if Some(*default_target) == effective_stop {
                        Vec::new()
                    } else if let Some(jmps) = self.region_jump(*default_target, loop_stack, true) {
                        jmps
                    } else {
                        self.structure_region(
                            *default_target,
                            effective_stop,
                            loop_stack,
                            active_ex_edges,
                            &mut d_vis,
                            depth + 1,
                        )?
                    };

                    let on_opcode =
                        matches!(expr, IrExpr::Local(var, _) if Some(*var) == self.config_opcode);
                    switches::append(
                        &mut out,
                        expr,
                        structured_cases,
                        default_body,
                        on_opcode,
                        || self.alloc_temp(),
                    )?;

                    if let Some(m) = merge {
                        if stop_at == Some(m) {
                            break;
                        }
                        if let Some(jmps) = self.region_jump(m, loop_stack, true) {
                            out.extend(jmps);
                            break;
                        }
                        cur = m;
                    } else {
                        break;
                    }
                }
            }
        }

        Some(out)
    }

    /// The enclosing loop's `for` latch when this loop's own test leaves for it: `for (...) {
    /// for (...) { ... } i += 32; }` compiles the inner loop's failing condition to a jump to
    /// `i += 32`, the statement after the inner loop. That is where the inner loop ends, not a
    /// `continue outer` (which also jumps there, from inside the body). The test is the header's
    /// branch (`while`/`for`) or the branch of a block that jumps back (`do`/`while`).
    fn exits_to_enclosing_latch(
        &self,
        header: u32,
        loop_set: &BTreeSet<u32>,
        loop_stack: &[LoopFrame],
    ) -> Option<u32> {
        let latch = loop_stack.last()?.latch?;
        if loop_stack
            .iter()
            .any(|f| f.header == latch || f.exit == Some(latch))
        {
            return None;
        }
        let tests_leave = |b: u32| {
            matches!(
                self.block_map.get(&b).map(|b| &b.terminator),
                Some(IrTerminator::CondBranch { true_target, false_target, .. })
                    if (*true_target == latch && loop_set.contains(false_target))
                        || (*false_target == latch && loop_set.contains(true_target))
            )
        };
        let latches = self
            .back_edges
            .get(&header)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        (tests_leave(header) || latches.iter().any(|&l| tests_leave(l))).then_some(latch)
    }

    /// Resolves a single post-loop continuation `M` (or `None` if all exits are pre-`break`/terminal
    /// tails reaching enclosing loops or `return`/`throw`) when a loop has multiple direct
    /// non-terminal exit targets.
    fn resolve_single_loop_exit(
        &self,
        header: u32,
        loop_set: &BTreeSet<u32>,
        exits: &BTreeSet<u32>,
        active_ex_edges: &[BlockExceptionEdge],
        loop_stack: &[LoopFrame],
    ) -> Option<Option<u32>> {
        // Candidate merge targets: `norm_post_doms[header]` first, then every exit in `exits`,
        // then BFS-reachable blocks from `exits` outside `loop_set` (handles multi-hop pre-break
        // tails like `if (x) a(); else b(); break;`).
        let mut candidates: Vec<u32> = Vec::new();
        if let Some(Some(pd)) = self.norm_post_doms.get(&header)
            && !loop_set.contains(pd)
            && !self.is_jump_target(*pd, loop_stack)
        {
            candidates.push(*pd);
        }
        for &e in exits {
            if !candidates.contains(&e) {
                candidates.push(e);
            }
        }
        let mut bfs_seen: HashSet<u32> = exits.iter().copied().collect();
        let mut bfs_q: VecDeque<u32> = exits.iter().copied().collect();
        while let Some(u) = bfs_q.pop_front() {
            if candidates.len() >= 48 {
                break;
            }
            if let Some(succs) = self.norm_succs.get(&u) {
                for &s in succs {
                    if !loop_set.contains(&s)
                        && !self.terminal_only.contains(&s)
                        && !self.is_jump_target(s, loop_stack)
                        && bfs_seen.insert(s)
                    {
                        if !candidates.contains(&s) {
                            candidates.push(s);
                        }
                        bfs_q.push_back(s);
                    }
                }
            }
        }

        // Prefer candidates reached by more exits (true merge points like `case 8 -> loop 9 -> 13`),
        // and break ties in favor of non-trivial continuations over tiny early-return tails.
        let reach_count = |cand: u32| -> usize {
            exits
                .iter()
                .filter(|&&e| {
                    e == cand
                        || self.pre_break_converges_to(
                            header,
                            e,
                            Some(cand),
                            loop_set,
                            active_ex_edges,
                            loop_stack,
                        ) == PreBreakOutcome::ReachesTarget
                })
                .count()
        };
        candidates.sort_by(|&a, &b| reach_count(b).cmp(&reach_count(a)));

        for cand in candidates {
            if exits.iter().all(|&e| {
                if e == cand {
                    return true;
                }
                match self.pre_break_converges_to(
                    header,
                    e,
                    Some(cand),
                    loop_set,
                    active_ex_edges,
                    loop_stack,
                ) {
                    PreBreakOutcome::ReachesTarget | PreBreakOutcome::EarlyExit => true,
                    PreBreakOutcome::Invalid => false,
                }
            }) {
                return Some(Some(cand));
            }
        }

        // All exits may be pre-break tails that jump to enclosing loops or terminals (no local exit).
        if exits.iter().all(|&e| {
            self.pre_break_converges_to(header, e, None, loop_set, active_ex_edges, loop_stack)
                != PreBreakOutcome::Invalid
        }) {
            return Some(None);
        }

        None
    }

    /// Finds a post-loop join block where all non-terminal exits of a multi-exit loop converge
    /// (falling back to `stop_at` if exits diverge into returns/throws).
    fn find_multi_exit_join(
        &self,
        header: u32,
        loop_set: &BTreeSet<u32>,
        exits: &BTreeSet<u32>,
        stop_at: Option<u32>,
        loop_stack: &[LoopFrame],
        active_ex_edges: &[BlockExceptionEdge],
    ) -> Option<u32> {
        if let Some(Some(pd)) = self.norm_post_doms.get(&header)
            && !loop_set.contains(pd)
            && !self.is_enclosing_jump_target(*pd, loop_stack)
            && self.ex_edges(*pd) == active_ex_edges
        {
            return Some(*pd);
        }
        // BFS from each exit (stopping at `stop_at`, `loop_set`, and enclosing jump targets)
        // and intersect reachable sets to find the earliest common merge block.
        let mut common: Option<HashSet<u32>> = None;
        let mut first_order: Vec<u32> = Vec::new();
        for (ei, &ex) in exits.iter().enumerate() {
            let mut reach = HashSet::new();
            let mut q = VecDeque::new();
            reach.insert(ex);
            q.push_back(ex);
            while let Some(u) = q.pop_front() {
                if ei == 0 {
                    first_order.push(u);
                }
                if stop_at == Some(u) || self.is_enclosing_jump_target(u, loop_stack) {
                    continue;
                }
                if let Some(succs) = self.norm_succs.get(&u) {
                    for &s in succs {
                        if !loop_set.contains(&s) && reach.insert(s) {
                            q.push_back(s);
                        }
                    }
                }
            }
            common = Some(match common {
                None => reach,
                Some(prev) => prev.intersection(&reach).copied().collect(),
            });
        }
        if let Some(cset) = common {
            for b in first_order {
                if cset.contains(&b)
                    && !exits.contains(&b)
                    && !self.is_enclosing_jump_target(b, loop_stack)
                    && self.ex_edges(b) == active_ex_edges
                {
                    return Some(b);
                }
            }
        }
        stop_at
    }

    fn pre_break_converges_to(
        &self,
        header: u32,
        start: u32,
        target: Option<u32>,
        loop_set: &BTreeSet<u32>,
        active_ex_edges: &[BlockExceptionEdge],
        loop_stack: &[LoopFrame],
    ) -> PreBreakOutcome {
        let mut visited = HashSet::new();
        let mut stack = vec![start];
        let mut reached_target = false;
        let mut saw_inner_loop = false;
        while let Some(u) = stack.pop() {
            if target == Some(u) {
                reached_target = true;
                continue;
            }
            // The loop being resolved nests inside every frame of `loop_stack`, so the innermost
            // frame's `for` latch is a `continue outer` target from it as well.
            if self.terminal_only.contains(&u) || self.is_enclosing_jump_target(u, loop_stack) {
                continue;
            }
            if loop_set.contains(&u) {
                return PreBreakOutcome::Invalid;
            }
            if self.loop_bodies.contains_key(&u) {
                if !dominates(self.doms, header, u) {
                    return PreBreakOutcome::Invalid;
                }
                saw_inner_loop = true;
            }
            if !visited.insert(u) {
                continue;
            }
            if visited.len() > 64 {
                return PreBreakOutcome::Invalid;
            }
            let Some(b) = self.block_map.get(&u) else {
                return PreBreakOutcome::Invalid;
            };
            if !is_edge_suffix(active_ex_edges, self.ex_edges(u)) {
                return PreBreakOutcome::Invalid;
            }
            match &b.terminator {
                IrTerminator::Return(_) | IrTerminator::Throw(_) | IrTerminator::Unreachable => {}
                _ => {
                    let Some(s_list) = self.norm_succs.get(&u) else {
                        return PreBreakOutcome::Invalid;
                    };
                    if s_list.is_empty() {
                        return PreBreakOutcome::Invalid;
                    }
                    for &v in s_list {
                        stack.push(v);
                    }
                }
            }
        }
        if reached_target {
            return PreBreakOutcome::ReachesTarget;
        }
        if saw_inner_loop {
            // A search may process a match in another loop and then return. Keep the
            // failing header test as the continuation. Only nest a cyclic alternative
            // when its entry dominates its body and there are no handler edges to follow.
            let header_exits_to_target = matches!(
                &self.block_map[&header].terminator,
                IrTerminator::CondBranch { true_target, false_target, .. }
                if (target == Some(*true_target) && loop_set.contains(false_target))
                    || (target == Some(*false_target) && loop_set.contains(true_target))
            );
            if !header_exits_to_target
                || !active_ex_edges.is_empty()
                || visited
                    .iter()
                    .any(|&u| !self.ex_edges(u).is_empty() || !dominates(self.doms, start, u))
            {
                return PreBreakOutcome::Invalid;
            }
        }
        PreBreakOutcome::EarlyExit
    }

    #[allow(clippy::too_many_arguments)]
    fn structure_try_catch(
        &self,
        try_entry: u32,
        full_try_edges: &[BlockExceptionEdge],
        new_edges: &[BlockExceptionEdge],
        outer_stop: Option<u32>,
        loop_stack: &[LoopFrame],
        outer_active_edges: &[BlockExceptionEdge],
        depth: usize,
    ) -> Option<(Vec<StructuredStmt>, Option<u32>)> {
        if depth > 512 {
            {
                struct_debug_fail_detail(
                    1156,
                    &format!(
                        "try_entry={try_entry} outer_stop={outer_stop:?} active={}",
                        outer_active_edges.len()
                    ),
                );
                return None;
            }
        }

        // Collect all blocks belonging to this try region (those whose exception_edges end with `full_try_edges`)
        let mut try_blocks: HashSet<u32> = HashSet::new();
        let mut try_exits: BTreeSet<u32> = BTreeSet::new();
        let mut queue = VecDeque::new();
        queue.push_back(try_entry);

        while let Some(id) = queue.pop_front() {
            if !try_blocks.insert(id) {
                continue;
            }
            let Some(b) = self.block_map.get(&id) else {
                continue;
            };
            for s in b.terminator.successors() {
                if self.block_map.contains_key(&s)
                    && (is_edge_suffix(full_try_edges, self.ex_edges(s))
                        || covered_inner_edges(self.ex_edges(s), full_try_edges, self.hierarchy)
                            .is_some())
                    && outer_stop != Some(s)
                {
                    queue.push_back(s);
                } else {
                    try_exits.insert(s);
                }
            }
        }

        let try_catch = |try_stop, catch_stop| {
            let try_body = self.structure_region(
                try_entry,
                try_stop,
                loop_stack,
                full_try_edges,
                &mut HashSet::new(),
                depth + 1,
            )?;
            let mut catches = Vec::with_capacity(new_edges.len());
            for edge in new_edges {
                let body = self.structure_region(
                    edge.handler_block,
                    catch_stop,
                    loop_stack,
                    outer_active_edges,
                    &mut HashSet::new(),
                    depth + 1,
                )?;
                catches.push(StructuredCatch {
                    catch_type: edge.catch_type.clone(),
                    body,
                });
            }
            Some(StructuredStmt::TryCatch { try_body, catches })
        };

        // Ignore pure Return/Throw terminal exits and enclosing loop headers/exits (`continue`/`break`)
        // when determining the single post-try continuation.
        let mut non_term_try_exits: Vec<u32> = try_exits
            .iter()
            .copied()
            .filter(|&e| !self.terminal_only.contains(&e) && !self.is_jump_target(e, loop_stack))
            .collect();
        if non_term_try_exits.len() > 1 {
            // A `continue`/`break` leaving through a non-throwing tail (`monitorExit(lock);
            // continue;`) is not where the `try` continues: it stays inside the `try` body.
            let kept: Vec<u32> = non_term_try_exits
                .iter()
                .copied()
                .filter(|&e| !self.is_jump_tail(e, loop_stack))
                .collect();
            if kept.len() == 1 {
                non_term_try_exits = kept;
            }
        }
        if non_term_try_exits.len() > 1 {
            let join = outer_stop.or_else(|| {
                self.full_post_doms
                    .get(&try_entry)
                    .copied()
                    .flatten()
                    .filter(|m| !try_blocks.contains(m))
            });
            return self.structure_try_exits(
                try_exits,
                join,
                loop_stack,
                outer_active_edges,
                depth,
                || try_catch(None, None),
            );
        }
        let try_normal_exit = non_term_try_exits
            .first()
            .copied()
            .or_else(|| (try_exits.len() == 1).then(|| *try_exits.iter().next().unwrap()));

        // If a catch handler skips past `try_normal_exit` (e.g. an inlined early return inside a
        // `catch` block jumping to a later post-try join or `outer_stop`), wrap `try/catch` plus
        // the post-try normal path up to `join` in a labeled block `$L: { ... break $L; }`.
        if let Some(te) = try_normal_exit
            && !new_edges.iter().all(|e| {
                self.all_paths_reach_or_exit(
                    e.handler_block,
                    te,
                    outer_stop,
                    loop_stack,
                    outer_active_edges,
                )
            })
            && let Some(join) = self.find_try_catch_join(
                try_entry,
                &try_blocks,
                te,
                new_edges,
                outer_stop,
                loop_stack,
                outer_active_edges,
            )
            && join != te
            && !self.is_jump_target(join, loop_stack)
        {
            let label = self.alloc_label();
            self.break_targets.borrow_mut().push(BreakScope {
                target: join,
                label,
            });
            let res = (|| -> Option<Vec<StructuredStmt>> {
                let tc = try_catch(Some(te), Some(te))?;
                let after = self.structure_region(
                    te,
                    Some(join),
                    loop_stack,
                    outer_active_edges,
                    &mut HashSet::new(),
                    depth + 1,
                )?;
                let mut block_stmts = Vec::with_capacity(1 + after.len());
                block_stmts.push(tc);
                block_stmts.extend(after);
                Some(block_stmts)
            })();
            self.break_targets.borrow_mut().pop();
            let block_stmts = res?;
            let stmts = if self.used_labels.borrow().contains(&label) {
                vec![StructuredStmt::Labeled {
                    label,
                    body: Box::new(StructuredStmt::Block(block_stmts)),
                }]
            } else {
                block_stmts
            };
            return Some((stmts, Some(join)));
        }

        // Determine merge point after both try and all catch handlers:
        // Use the full-CFG post-dominator of `try_entry` (which accounts for both normal and catch
        // paths), or fall back to `try_normal_exit` / `outer_stop`.
        let pdom = self.full_post_doms.get(&try_entry).copied().flatten();
        let post_try = match (try_normal_exit, pdom) {
            (Some(te), Some(pd)) if te == pd => Some(te),
            (Some(te), _) => Some(te),
            (None, Some(pd)) if !try_blocks.contains(&pd) => Some(pd),
            _ => outer_stop,
        };

        let body = try_catch(try_normal_exit.or(outer_stop), post_try.or(outer_stop))?;
        Some((vec![body], post_try))
    }

    /// Checks whether treating `outer_merge` as a labeled `break $L` target exposes a strictly
    /// closer, non-trivial shared merge block between `true_target` and `false_target`.
    fn find_earlier_merge_with_break(
        &self,
        cur: u32,
        true_target: u32,
        false_target: u32,
        outer_merge: u32,
        loop_stack: &[LoopFrame],
        active_ex_edges: &[BlockExceptionEdge],
    ) -> Option<u32> {
        self.break_targets.borrow_mut().push(BreakScope {
            target: outer_merge,
            label: u32::MAX,
        });
        let inner = self.find_branch_merge(
            cur,
            true_target,
            false_target,
            Some(outer_merge),
            loop_stack,
            active_ex_edges,
        );
        self.break_targets.borrow_mut().pop();
        let mi = inner?;
        if mi == outer_merge {
            return None;
        }
        // Skip trivial 1-block `Goto(outer_merge)` tails where plain `if/else` is cleaner.
        if let Some(b) = self.block_map.get(&mi)
            && matches!(b.terminator, IrTerminator::Goto(t) if t == outer_merge)
            && self.ex_edges(mi) == active_ex_edges
        {
            return None;
        }
        Some(mi)
    }

    /// Finds the tightest sound join block reached by both `try_normal_exit` and all catch
    /// handlers when at least one catch skips past `try_normal_exit`.
    #[allow(clippy::too_many_arguments)]
    fn find_try_catch_join(
        &self,
        try_entry: u32,
        try_blocks: &HashSet<u32>,
        te: u32,
        new_edges: &[BlockExceptionEdge],
        outer_stop: Option<u32>,
        loop_stack: &[LoopFrame],
        outer_active_edges: &[BlockExceptionEdge],
    ) -> Option<u32> {
        let reach_te = self.bfs_branch_reach(te, outer_stop, None, loop_stack, outer_active_edges);
        let mut common: HashMap<u32, usize> = reach_te;
        for e in new_edges {
            if self.all_paths_reach_or_exit(
                e.handler_block,
                te,
                outer_stop,
                loop_stack,
                outer_active_edges,
            ) {
                continue;
            }
            let reach_h = self.bfs_branch_reach(
                e.handler_block,
                outer_stop,
                None,
                loop_stack,
                outer_active_edges,
            );
            common.retain(|b, d| {
                if let Some(&dh) = reach_h.get(b) {
                    *d += dh;
                    true
                } else {
                    false
                }
            });
        }
        let mut cands: Vec<(usize, u32)> = common
            .into_iter()
            .filter(|&(b, _)| {
                b != te
                    && !try_blocks.contains(&b)
                    && self.ex_edges(b) == outer_active_edges
                    && !self.is_jump_target(b, loop_stack)
                    && !self.terminal_only.contains(&b)
            })
            .map(|(b, d)| (d, b))
            .collect();
        cands.sort_unstable();
        for (_, cand) in cands {
            if self.all_paths_reach_or_exit(te, cand, outer_stop, loop_stack, outer_active_edges)
                && new_edges.iter().all(|e| {
                    self.all_paths_reach_or_exit(
                        e.handler_block,
                        cand,
                        outer_stop,
                        loop_stack,
                        outer_active_edges,
                    )
                })
            {
                return Some(cand);
            }
        }
        if let Some(pd) = self.full_post_doms.get(&try_entry).copied().flatten()
            && pd != te
            && !try_blocks.contains(&pd)
            && self.ex_edges(pd) == outer_active_edges
        {
            return Some(pd);
        }
        outer_stop
    }
}

/// Returns true if `outer` is a suffix of `inner` (i.e. `inner` has all of `outer`'s handlers
/// plus zero or more inner handlers at the front).
fn is_edge_suffix(outer: &[BlockExceptionEdge], inner: &[BlockExceptionEdge]) -> bool {
    inner.len() >= outer.len() && &inner[inner.len() - outer.len()..] == outer
}

/// Exception-hierarchy coverage check for CFG exception-table normalization.
fn cfg_catch_covers(
    outer: Option<&str>,
    inner: Option<&str>,
    hierarchy: Option<&ClassHierarchy>,
) -> bool {
    if catch_type_covers_opt(outer, inner, hierarchy) {
        return true;
    }
    match (outer, inner) {
        (Some("java/lang/Exception"), Some(i)) => {
            (i.starts_with("java/") || i.starts_with("javax/")) && i.ends_with("Exception")
        }
        _ => false,
    }
}

/// If `block_ex_edges` can legally nest inside `active_ex_edges` even though `active_ex_edges` is
/// not a literal suffix (because `block_ex_edges` catches all unmatched outer exception types),
/// returns the inner `new_edges` prefix to wrap with `try/catch` (stripping any shared suffix
/// already handled by `active_ex_edges`).
fn covered_inner_edges<'a>(
    block_ex_edges: &'a [BlockExceptionEdge],
    active_ex_edges: &[BlockExceptionEdge],
    hierarchy: Option<&ClassHierarchy>,
) -> Option<&'a [BlockExceptionEdge]> {
    if block_ex_edges.is_empty() {
        return None;
    }
    let common_suffix = block_ex_edges
        .iter()
        .rev()
        .zip(active_ex_edges.iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if common_suffix == 0 {
        return None;
    }
    let inner_new = &block_ex_edges[..block_ex_edges.len() - common_suffix];
    if inner_new.is_empty() {
        return None;
    }
    let unmatched_outer = &active_ex_edges[..active_ex_edges.len() - common_suffix];
    let all_covered = unmatched_outer.iter().all(|oe| {
        inner_new.iter().any(|ie| {
            cfg_catch_covers(
                ie.catch_type.as_deref(),
                oe.catch_type.as_deref(),
                hierarchy,
            )
        })
    });
    all_covered.then_some(inner_new)
}

/// Clean up structured AST for human readability:
/// - Flatten guard clauses (`if (c) { return/throw/break/continue; } else { rest }` -> `if (c) { ... } rest`)
/// - Flip inverted `if/else` staircases (`if (c) { if (...) ... } else { action }` -> `if (!c) { action } else if (...)`)
/// - Fold `if (a) { if (b) { X } }` -> `if (a && b) { X }`
/// - Fold consecutive identical guards `if (a) { return X; } if (b) { return X; }` -> `if (a || b) { return X; }`
/// - Strip redundant trailing `Continue` at the bottom of loops (including inside tail branches & try/catch)
/// - Lift loop-exit tails (`while (true) { if (c) { body } return x; }` -> `while (c) { body } return x;`)
/// - Convert `while (true) { if (c) break; body... }` -> `while (!c) { body... }` and `do { ... } while (c)`
/// - Recover classic `for (init; cond; step)` loops
/// - Fold `if (c) return false; return true;` -> `return !c;`
fn polish_structured(stmts: &mut Vec<StructuredStmt>) {
    // Run to fixed point (capped at 12 iterations) so deep negative guard staircases and
    // cascading cleanups (branch pruning -> staircase unwind -> while -> for -> &&/||) all finish.
    for _ in 0..12 {
        let before = stmts.clone();
        let mut known = HashMap::new();
        propagate_known_int_locals(stmts, &mut known);
        polish_pass(stmts);
        if *stmts == before {
            break;
        }
    }
    // Final readability pass: convert trailing `if (...) { ... continue; }` chains inside loops
    // into idiomatic `if / else if / else` chains, flatten disjoint negated-guard staircases
    // (`if (x != C) { if (x == K) { ... } else { ... } }`), and recover `v >= lo && v < hi` ranges.
    fold_loop_else_if_chains(stmts);
    fold_else_exit_chains(stmts, true);
    chain_guards_at_the_end(stmts, false);
    flatten_disjoint_ne_guards_in_stmts(stmts);
    normalize_else_if_ranges_in_stmts(stmts);
    merge_duplicated_branch_tails(stmts);
    sink_tails_into_sole_catch(stmts);
    drop_unreachable_tails(stmts);
    unwrap_nonthrowing_trys(stmts);
    // Last: the catch it turns into a `finally` would mean something else to the passes above.
    fold_synchronized_finally(stmts);
}

/// `try { return; } catch (e) { ... }` → `return;`: a handler around statements that cannot throw
/// never runs. javac's `synchronized` catch-all covers its own `monitorexit; return` this way.
fn unwrap_nonthrowing_trys(stmts: &mut Vec<StructuredStmt>) {
    fn atom(e: &IrExpr) -> bool {
        matches!(
            e,
            IrExpr::Local(..)
                | IrExpr::Temp(..)
                | IrExpr::StackReg(..)
                | IrExpr::This(_)
                | IrExpr::Null
                | IrExpr::IntConst(_)
                | IrExpr::LongConst(_)
                | IrExpr::FloatConst(_)
                | IrExpr::DoubleConst(_)
                | IrExpr::StringConst(_)
        )
    }
    fn cannot_throw(s: &StructuredStmt) -> bool {
        match s {
            StructuredStmt::Return(None)
            | StructuredStmt::Break
            | StructuredStmt::Continue
            | StructuredStmt::BreakLabel(_)
            | StructuredStmt::ContinueLabel(_) => true,
            StructuredStmt::Return(Some(e)) => atom(e),
            StructuredStmt::Ir(
                IrStmt::AssignLocal { value, .. }
                | IrStmt::AssignTemp { value, .. }
                | IrStmt::AssignStackReg { value, .. },
            ) => atom(value),
            _ => false,
        }
    }
    for s in stmts.iter_mut() {
        for_each_child_body(s, &mut unwrap_nonthrowing_trys);
    }
    let mut i = 0;
    while i < stmts.len() {
        if let StructuredStmt::TryCatch { try_body, .. } = &stmts[i]
            && try_body.iter().all(cannot_throw)
        {
            let body = try_body.clone();
            let n = body.len();
            stmts.splice(i..=i, body);
            i += n;
            continue;
        }
        i += 1;
    }
}

/// Structuring copies a shared tail into each path that reaches it. Undoes the copies that leave
/// it written twice in a row: `if (c) { A; T } T` → `if (c) { A } T` when `T` is everything after
/// the `if`, and `if (c) { A; T } else { B; T }` → `if (c) { A } else { B } T`.
fn merge_duplicated_branch_tails(stmts: &mut Vec<StructuredStmt>) {
    for s in stmts.iter_mut() {
        for_each_child_body(s, &mut merge_duplicated_branch_tails);
    }
    let mut i = 0;
    while i < stmts.len() {
        let rest_len = stmts.len() - i - 1;
        let (head, rest) = stmts.split_at_mut(i + 1);
        if let StructuredStmt::If {
            then_body,
            else_body,
            ..
        } = &mut head[i]
        {
            if else_body.is_empty()
                && rest_len > 0
                && then_body.len() > rest_len
                && then_body[then_body.len() - rest_len..] == *rest
            {
                then_body.truncate(then_body.len() - rest_len);
            } else if !else_body.is_empty() {
                let common = then_body
                    .iter()
                    .rev()
                    .zip(else_body.iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
                if common > 0 && common < then_body.len() && common < else_body.len() {
                    let tail: Vec<StructuredStmt> =
                        then_body.drain(then_body.len() - common..).collect();
                    else_body.truncate(else_body.len() - common);
                    stmts.splice(i + 1..i + 1, tail);
                }
            }
        }
        i += 1;
    }
}

/// `try { ...exits } catch (e) { ... } tail` → `try { ...exits } catch (e) { ...; tail }` when the
/// `try` body never falls through: the tail is then reached only from the catch, which is where
/// it belongs (and where it can use the caught exception without carrying it in a stack slot).
fn sink_tails_into_sole_catch(stmts: &mut Vec<StructuredStmt>) {
    for s in stmts.iter_mut() {
        for_each_child_body(s, &mut sink_tails_into_sole_catch);
    }
    let mut i = 0;
    while i < stmts.len() {
        if let StructuredStmt::TryCatch { try_body, catches } = &stmts[i]
            && catches.len() == 1
            && i + 1 < stmts.len()
            && definitely_exits_or_continues(try_body)
            && !definitely_exits_or_continues(&catches[0].body)
        {
            let tail: Vec<StructuredStmt> = stmts.drain(i + 1..).collect();
            if let StructuredStmt::TryCatch { catches, .. } = &mut stmts[i] {
                catches[0].body.extend(tail);
                sink_tails_into_sole_catch(&mut catches[0].body);
            }
            break;
        }
        i += 1;
    }
}

/// The `catch_type` of a [`StructuredCatch`] that is really a `finally` block: its body runs on
/// every way out of the `try` (see `fold_synchronized_finally`).
pub const FINALLY_CATCH: &str = "\u{0}finally";

/// The variable an expression names, ignoring its static type.
#[derive(PartialEq)]
enum VarRef {
    Local(LocalVar),
    Temp(u32),
    Stack(StackReg),
}

fn var_ref(e: &IrExpr) -> Option<VarRef> {
    match e {
        IrExpr::Local(lv, _) => Some(VarRef::Local(*lv)),
        IrExpr::Temp(id, _) => Some(VarRef::Temp(*id)),
        IrExpr::StackReg(r, _) => Some(VarRef::Stack(*r)),
        _ => None,
    }
}

fn is_release_of(s: &StructuredStmt, lock: &IrExpr) -> bool {
    matches!(s, StructuredStmt::Ir(IrStmt::MonitorExit(l)) if l == lock)
}

/// `[e = caught;] monitorExit(lock); throw caught;`: a `synchronized` block's catch-all.
fn releases_and_rethrows(body: &[StructuredStmt], lock: &IrExpr) -> bool {
    let [
        prefix @ ..,
        StructuredStmt::Ir(IrStmt::MonitorExit(l)),
        StructuredStmt::Throw(thrown),
    ] = body
    else {
        return false;
    };
    if l != lock {
        return false;
    }
    let mut holders = vec![VarRef::Stack(StackReg {
        slot: 0,
        bucket: lazarus_ir::types::TypeBucket::Ref,
    })];
    let holds = |e: &IrExpr, holders: &[VarRef]| var_ref(e).is_some_and(|v| holders.contains(&v));
    for p in prefix {
        let (dst, value) = match p {
            StructuredStmt::Ir(IrStmt::AssignLocal { dst, value }) => (VarRef::Local(*dst), value),
            StructuredStmt::Ir(IrStmt::AssignTemp { id, value, .. }) => (VarRef::Temp(*id), value),
            StructuredStmt::Ir(IrStmt::AssignStackReg { reg, value, .. }) => {
                (VarRef::Stack(*reg), value)
            }
            _ => return false,
        };
        if !holds(value, &holders) {
            return false;
        }
        holders.push(dst);
    }
    holds(thrown, &holders)
}

/// Removes the `monitorExit(lock)` right before each jump that leaves the statements (`return`,
/// and `break`/`continue` past every loop, switch and label opened inside them). False when such
/// a jump is not preceded by one, so the lock would not be released the `synchronized` way.
fn strip_releases_before_exits(
    stmts: &mut Vec<StructuredStmt>,
    lock: &IrExpr,
    loops: usize,
    switches: usize,
    labels: &mut Vec<u32>,
) -> bool {
    let mut k = 0;
    while k < stmts.len() {
        let leaves = match &stmts[k] {
            StructuredStmt::Return(_) | StructuredStmt::ReturnBool(_) => true,
            StructuredStmt::Break => loops == 0 && switches == 0,
            StructuredStmt::Continue => loops == 0,
            StructuredStmt::BreakLabel(l) | StructuredStmt::ContinueLabel(l) => !labels.contains(l),
            _ => false,
        };
        if leaves {
            if k == 0 || !is_release_of(&stmts[k - 1], lock) {
                return false;
            }
            stmts.remove(k - 1);
            continue;
        }
        if !strip_releases_in_stmt(&mut stmts[k], lock, loops, switches, labels) {
            return false;
        }
        k += 1;
    }
    true
}

fn strip_releases_in_stmt(
    s: &mut StructuredStmt,
    lock: &IrExpr,
    loops: usize,
    switches: usize,
    labels: &mut Vec<u32>,
) -> bool {
    match s {
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => {
            strip_releases_before_exits(then_body, lock, loops, switches, labels)
                && strip_releases_before_exits(else_body, lock, loops, switches, labels)
        }
        StructuredStmt::While { body, .. }
        | StructuredStmt::For { body, .. }
        | StructuredStmt::DoWhile { body, .. }
        | StructuredStmt::Loop { body } => {
            strip_releases_before_exits(body, lock, loops + 1, switches, labels)
        }
        StructuredStmt::Block(body) => {
            strip_releases_before_exits(body, lock, loops, switches, labels)
        }
        StructuredStmt::Switch { cases, default, .. } => {
            cases
                .iter_mut()
                .all(|(_, b)| strip_releases_before_exits(b, lock, loops, switches + 1, labels))
                && strip_releases_before_exits(default, lock, loops, switches + 1, labels)
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            strip_releases_before_exits(try_body, lock, loops, switches, labels)
                && catches.iter_mut().all(|c| {
                    strip_releases_before_exits(&mut c.body, lock, loops, switches, labels)
                })
        }
        StructuredStmt::Labeled { label, body } => {
            labels.push(*label);
            let ok = strip_releases_in_stmt(body, lock, loops, switches, labels);
            labels.pop();
            ok
        }
        StructuredStmt::Dispatch { .. } => false,
        _ => true,
    }
}

fn contains_release(stmts: &[StructuredStmt], lock: &IrExpr) -> bool {
    stmts.iter().any(|s| {
        if is_release_of(s, lock) {
            return true;
        }
        let mut found = false;
        let mut copy = s.clone();
        for_each_child_body(&mut copy, &mut |b| found |= contains_release(b, lock));
        found
    })
}

/// `monitorEnter(L); try { ...; monitorExit(L); continue; ... } catch (e) { monitorExit(L);
/// throw e; } monitorExit(L);` → `monitorEnter(L); try { ...; continue; ... } finally {
/// monitorExit(L); }`. This is how javac compiles `synchronized`: the lock is released on every way
/// out of the block, which is what `finally` says. Done only when every exit releases `L` right
/// before leaving, and nothing else in the block does.
fn fold_synchronized_finally(stmts: &mut Vec<StructuredStmt>) {
    for s in stmts.iter_mut() {
        for_each_child_body(s, &mut fold_synchronized_finally);
    }
    let mut i = 1;
    while i < stmts.len() {
        let (
            StructuredStmt::Ir(IrStmt::MonitorEnter(lock)),
            StructuredStmt::TryCatch { try_body, catches },
        ) = (&stmts[i - 1], &stmts[i])
        else {
            i += 1;
            continue;
        };
        let lock = lock.clone();
        let [c] = catches.as_slice() else {
            i += 1;
            continue;
        };
        if !matches!(c.catch_type.as_deref(), None | Some("java/lang/Throwable"))
            || !releases_and_rethrows(&c.body, &lock)
        {
            i += 1;
            continue;
        }
        let trailing = stmts.get(i + 1).is_some_and(|s| is_release_of(s, &lock));
        if !trailing && !definitely_exits_or_continues(try_body) {
            i += 1;
            continue;
        }
        let mut body = try_body.clone();
        if !strip_releases_before_exits(&mut body, &lock, 0, 0, &mut Vec::new())
            || contains_release(&body, &lock)
        {
            i += 1;
            continue;
        }
        stmts[i] = StructuredStmt::TryCatch {
            try_body: body,
            catches: vec![StructuredCatch {
                catch_type: Some(FINALLY_CATCH.to_string()),
                body: vec![StructuredStmt::Ir(IrStmt::MonitorExit(lock))],
            }],
        };
        if trailing {
            stmts.remove(i + 1);
        }
        i += 1;
    }
}

/// Calls `f` on every statement list directly nested in `s`.
fn for_each_child_body(s: &mut StructuredStmt, f: &mut dyn FnMut(&mut Vec<StructuredStmt>)) {
    match s {
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => {
            f(then_body);
            f(else_body);
        }
        StructuredStmt::While { body, .. }
        | StructuredStmt::For { body, .. }
        | StructuredStmt::DoWhile { body, .. }
        | StructuredStmt::Loop { body }
        | StructuredStmt::Block(body) => f(body),
        StructuredStmt::Switch { cases, default, .. } => {
            for (_, b) in cases.iter_mut() {
                f(b);
            }
            f(default);
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            f(try_body);
            for c in catches.iter_mut() {
                f(&mut c.body);
            }
        }
        StructuredStmt::Labeled { body, .. } => for_each_child_body(body, f),
        _ => {}
    }
}

/// Structuring can duplicate a shared tail after every path to it already exits.
/// Clean child bodies first so an unreachable suffix cannot hide their last reachable statement.
fn drop_unreachable_tails(stmts: &mut Vec<StructuredStmt>) {
    if let Some(pos) = stmts.iter_mut().position(|stmt| {
        for_each_child_body(stmt, &mut drop_unreachable_tails);
        stmt_definitely_exits(stmt)
    }) {
        stmts.truncate(pos + 1);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum KnownKey {
    Local(LocalVar),
    ThisField(String, String),
    LocalField(LocalVar, String, String),
    ArrayLen(Box<KnownKey>),
}

impl KnownKey {
    fn depends_on_heap(&self) -> bool {
        match self {
            KnownKey::Local(_) => false,
            KnownKey::ThisField(_, _) | KnownKey::LocalField(_, _, _) => true,
            KnownKey::ArrayLen(inner) => inner.depends_on_heap(),
        }
    }

    fn depends_on_local(&self, lv: LocalVar) -> bool {
        match self {
            KnownKey::Local(l) | KnownKey::LocalField(l, _, _) => *l == lv,
            KnownKey::ThisField(_, _) => false,
            KnownKey::ArrayLen(inner) => inner.depends_on_local(lv),
        }
    }
}

/// Path-sensitive integer-interval propagation for locals, `this.field`, `local.field`, and `.length`
/// inside structured control flow. Prunes duplicated/contradictory branches (e.g. `if (v < 40) { if (v >= 60) ... }`
/// or `if (x === 3) { if (x === 7) ... }`), simultaneously removing dead code and preventing TS2367.
fn propagate_known_int_locals(
    stmts: &mut Vec<StructuredStmt>,
    known: &mut HashMap<KnownKey, (i32, i32)>,
) {
    let mut out = Vec::with_capacity(stmts.len());
    for s in stmts.drain(..) {
        match s {
            StructuredStmt::If {
                cond,
                mut then_body,
                mut else_body,
            } => match simplify_cond_with_known(cond, known) {
                SimplifiedCond::AlwaysTrue => {
                    propagate_known_int_locals(&mut then_body, known);
                    out.extend(then_body);
                    continue;
                }
                SimplifiedCond::AlwaysFalse => {
                    propagate_known_int_locals(&mut else_body, known);
                    out.extend(else_body);
                    continue;
                }
                SimplifiedCond::Cond(cond) => {
                    if cond_may_mutate_heap(&cond) {
                        clear_field_facts(known);
                    }
                    let mut then_known = known.clone();
                    add_cond_facts(&cond, true, &mut then_known);
                    propagate_known_int_locals(&mut then_body, &mut then_known);

                    let mut else_known = known.clone();
                    add_cond_facts(&cond, false, &mut else_known);
                    propagate_known_int_locals(&mut else_body, &mut else_known);

                    let then_terms = always_terminates(&then_body);
                    let else_terms = !else_body.is_empty() && always_terminates(&else_body);
                    if then_terms && !else_terms {
                        *known = else_known;
                    } else if else_terms && !then_terms {
                        *known = then_known;
                    } else {
                        let mut written = HashSet::new();
                        let mut heap_mut = false;
                        collect_written_effects(&then_body, &mut written, &mut heap_mut);
                        collect_written_effects(&else_body, &mut written, &mut heap_mut);
                        clear_local_facts(known, &written);
                        if heap_mut {
                            clear_field_facts(known);
                        }
                    }

                    out.push(StructuredStmt::If {
                        cond,
                        then_body,
                        else_body,
                    });
                }
            },
            StructuredStmt::While { cond, mut body } => {
                let mut written = HashSet::new();
                let mut heap_mut = cond_may_mutate_heap(&cond);
                collect_written_effects(&body, &mut written, &mut heap_mut);
                clear_local_facts(known, &written);
                if heap_mut {
                    clear_field_facts(known);
                }
                let mut body_known = known.clone();
                add_cond_facts(&cond, true, &mut body_known);
                clear_local_facts(&mut body_known, &written);
                if heap_mut {
                    clear_field_facts(&mut body_known);
                }
                propagate_known_int_locals(&mut body, &mut body_known);
                out.push(StructuredStmt::While { cond, body });
            }
            StructuredStmt::For {
                init,
                cond,
                step,
                mut body,
            } => {
                let mut written = HashSet::new();
                let mut heap_mut = cond_may_mutate_heap(&cond);
                if let Some(st) = &init {
                    collect_written_effect_ir(st, &mut written, &mut heap_mut);
                }
                if let Some(st) = &step {
                    collect_written_effect_ir(st, &mut written, &mut heap_mut);
                }
                collect_written_effects(&body, &mut written, &mut heap_mut);
                clear_local_facts(known, &written);
                if heap_mut {
                    clear_field_facts(known);
                }
                let mut body_known = known.clone();
                add_cond_facts(&cond, true, &mut body_known);
                clear_local_facts(&mut body_known, &written);
                if heap_mut {
                    clear_field_facts(&mut body_known);
                }
                propagate_known_int_locals(&mut body, &mut body_known);
                out.push(StructuredStmt::For {
                    init,
                    cond,
                    step,
                    body,
                });
            }
            StructuredStmt::DoWhile { mut body, cond } => {
                let mut written = HashSet::new();
                let mut heap_mut = cond_may_mutate_heap(&cond);
                collect_written_effects(&body, &mut written, &mut heap_mut);
                clear_local_facts(known, &written);
                if heap_mut {
                    clear_field_facts(known);
                }
                let mut body_known = known.clone();
                propagate_known_int_locals(&mut body, &mut body_known);
                out.push(StructuredStmt::DoWhile { body, cond });
            }
            StructuredStmt::Loop { mut body } => {
                let mut written = HashSet::new();
                let mut heap_mut = false;
                collect_written_effects(&body, &mut written, &mut heap_mut);
                clear_local_facts(known, &written);
                if heap_mut {
                    clear_field_facts(known);
                }
                let mut body_known = known.clone();
                propagate_known_int_locals(&mut body, &mut body_known);
                out.push(StructuredStmt::Loop { body });
            }
            StructuredStmt::Block(mut body) => {
                let mut written = HashSet::new();
                let mut heap_mut = false;
                collect_written_effects(&body, &mut written, &mut heap_mut);
                let mut body_known = known.clone();
                propagate_known_int_locals(&mut body, &mut body_known);
                clear_local_facts(known, &written);
                if heap_mut {
                    clear_field_facts(known);
                }
                out.push(StructuredStmt::Block(body));
            }
            StructuredStmt::Labeled { label, body } => {
                let mut inner = vec![*body];
                propagate_known_int_locals(&mut inner, known);
                if inner.len() == 1 {
                    out.push(StructuredStmt::Labeled {
                        label,
                        body: Box::new(inner.remove(0)),
                    });
                } else {
                    out.extend(inner);
                }
            }
            StructuredStmt::Switch {
                expr,
                mut cases,
                mut default,
            } => {
                if expr_may_mutate_heap(&expr) {
                    clear_field_facts(known);
                }
                let mut written = HashSet::new();
                let mut heap_mut = false;
                for (keys, b) in &mut cases {
                    let mut c_known = known.clone();
                    if keys.len() == 1
                        && let Some(k) = expr_to_known_key(&expr)
                    {
                        c_known.insert(k, (keys[0], keys[0]));
                    }
                    propagate_known_int_locals(b, &mut c_known);
                    collect_written_effects(b, &mut written, &mut heap_mut);
                }
                let mut d_known = known.clone();
                propagate_known_int_locals(&mut default, &mut d_known);
                collect_written_effects(&default, &mut written, &mut heap_mut);
                clear_local_facts(known, &written);
                if heap_mut {
                    clear_field_facts(known);
                }
                out.push(StructuredStmt::Switch {
                    expr,
                    cases,
                    default,
                });
            }
            StructuredStmt::TryCatch {
                mut try_body,
                mut catches,
            } => {
                let mut try_written = HashSet::new();
                let mut try_heap = false;
                collect_written_effects(&try_body, &mut try_written, &mut try_heap);
                let mut try_known = known.clone();
                propagate_known_int_locals(&mut try_body, &mut try_known);
                clear_local_facts(known, &try_written);
                if try_heap {
                    clear_field_facts(known);
                }
                let mut catch_written = HashSet::new();
                let mut catch_heap = false;
                for c in &mut catches {
                    let mut c_known = known.clone();
                    propagate_known_int_locals(&mut c.body, &mut c_known);
                    collect_written_effects(&c.body, &mut catch_written, &mut catch_heap);
                }
                clear_local_facts(known, &catch_written);
                if catch_heap {
                    clear_field_facts(known);
                }
                out.push(StructuredStmt::TryCatch { try_body, catches });
            }
            StructuredStmt::Ir(stmt) => {
                let mut written = HashSet::new();
                let mut heap_mut = false;
                collect_written_effect_ir(&stmt, &mut written, &mut heap_mut);
                clear_local_facts(known, &written);
                if heap_mut {
                    clear_field_facts(known);
                }
                if let IrStmt::AssignLocal { dst, value } = &stmt {
                    if let IrExpr::IntConst(v) = value {
                        known.insert(KnownKey::Local(*dst), (*v, *v));
                    }
                } else if let IrStmt::PutField {
                    receiver,
                    field,
                    value,
                } = &stmt
                    && matches!(receiver, IrExpr::This(_))
                    && let IrExpr::IntConst(v) = value
                {
                    known.insert(
                        KnownKey::ThisField(field.owner.clone(), field.name.clone()),
                        (*v, *v),
                    );
                }
                out.push(StructuredStmt::Ir(stmt));
            }
            other => out.push(other),
        }
    }
    *stmts = out;
}

fn clear_field_facts(known: &mut HashMap<KnownKey, (i32, i32)>) {
    known.retain(|k, _| !k.depends_on_heap());
}

fn clear_local_facts(known: &mut HashMap<KnownKey, (i32, i32)>, written: &HashSet<LocalVar>) {
    if written.is_empty() {
        return;
    }
    known.retain(|k, _| !written.iter().any(|lv| k.depends_on_local(*lv)));
}

fn expr_to_known_key(e: &IrExpr) -> Option<KnownKey> {
    match e {
        IrExpr::Local(lv, _) => Some(KnownKey::Local(*lv)),
        IrExpr::GetField {
            receiver, field, ..
        } => match receiver.as_ref() {
            IrExpr::This(_) => Some(KnownKey::ThisField(field.owner.clone(), field.name.clone())),
            IrExpr::Local(lv, _) => Some(KnownKey::LocalField(
                *lv,
                field.owner.clone(),
                field.name.clone(),
            )),
            _ => None,
        },
        IrExpr::ArrayLength(inner) => {
            expr_to_known_key(inner).map(|k| KnownKey::ArrayLen(Box::new(k)))
        }
        _ => None,
    }
}

enum SimplifiedCond {
    AlwaysTrue,
    AlwaysFalse,
    Cond(IrCondition),
}

fn eval_known_range(e: &IrExpr, known: &HashMap<KnownKey, (i32, i32)>) -> Option<(i32, i32)> {
    match e {
        IrExpr::IntConst(v) => Some((*v, *v)),
        other => expr_to_known_key(other).and_then(|k| known.get(&k).copied()),
    }
}

fn eval_cmp_range(op: CmpOp, l: (i32, i32), r: (i32, i32)) -> Option<bool> {
    let (l_lo, l_hi) = l;
    let (r_lo, r_hi) = r;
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

fn simplify_cond_with_known(
    cond: IrCondition,
    known: &HashMap<KnownKey, (i32, i32)>,
) -> SimplifiedCond {
    match cond {
        IrCondition::IntCmp { op, lhs, rhs } => {
            if let (Some(l), Some(r)) =
                (eval_known_range(&lhs, known), eval_known_range(&rhs, known))
                && let Some(res) = eval_cmp_range(op, l, r)
            {
                if res {
                    SimplifiedCond::AlwaysTrue
                } else {
                    SimplifiedCond::AlwaysFalse
                }
            } else {
                SimplifiedCond::Cond(IrCondition::IntCmp { op, lhs, rhs })
            }
        }
        IrCondition::And(a, b) => match simplify_cond_with_known(*a, known) {
            SimplifiedCond::AlwaysFalse => SimplifiedCond::AlwaysFalse,
            SimplifiedCond::AlwaysTrue => simplify_cond_with_known(*b, known),
            SimplifiedCond::Cond(a2) => {
                // `a2` is known to hold when evaluating `b`
                let mut b_known = known.clone();
                if cond_may_mutate_heap(&a2) {
                    clear_field_facts(&mut b_known);
                }
                add_cond_facts(&a2, true, &mut b_known);
                let a2_pure = cond_is_pure(&a2);
                let b_backup = if a2_pure { None } else { Some(b.clone()) };
                match simplify_cond_with_known(*b, &b_known) {
                    SimplifiedCond::AlwaysTrue => SimplifiedCond::Cond(a2),
                    SimplifiedCond::AlwaysFalse if a2_pure => SimplifiedCond::AlwaysFalse,
                    SimplifiedCond::AlwaysFalse => {
                        SimplifiedCond::Cond(IrCondition::And(Box::new(a2), b_backup.unwrap()))
                    }
                    SimplifiedCond::Cond(b2) => {
                        SimplifiedCond::Cond(IrCondition::And(Box::new(a2), Box::new(b2)))
                    }
                }
            }
        },
        IrCondition::Or(a, b) => match simplify_cond_with_known(*a, known) {
            SimplifiedCond::AlwaysTrue => SimplifiedCond::AlwaysTrue,
            SimplifiedCond::AlwaysFalse => simplify_cond_with_known(*b, known),
            SimplifiedCond::Cond(a2) => {
                // `!a2` is known to hold when evaluating `b`
                let mut b_known = known.clone();
                if cond_may_mutate_heap(&a2) {
                    clear_field_facts(&mut b_known);
                }
                add_cond_facts(&a2, false, &mut b_known);
                let a2_pure = cond_is_pure(&a2);
                let b_backup = if a2_pure { None } else { Some(b.clone()) };
                match simplify_cond_with_known(*b, &b_known) {
                    SimplifiedCond::AlwaysFalse => SimplifiedCond::Cond(a2),
                    SimplifiedCond::AlwaysTrue if a2_pure => SimplifiedCond::AlwaysTrue,
                    SimplifiedCond::AlwaysTrue => {
                        SimplifiedCond::Cond(IrCondition::Or(Box::new(a2), b_backup.unwrap()))
                    }
                    SimplifiedCond::Cond(b2) => {
                        SimplifiedCond::Cond(IrCondition::Or(Box::new(a2), Box::new(b2)))
                    }
                }
            }
        },
        other => SimplifiedCond::Cond(other),
    }
}

fn expr_is_pure_read(e: &IrExpr) -> bool {
    e.is_pure_atom()
        || matches!(e, IrExpr::Local(_, _))
        || matches!(
            e,
            IrExpr::GetField { receiver, .. } if matches!(receiver.as_ref(), IrExpr::This(_))
        )
}

fn cond_is_pure(cond: &IrCondition) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_is_pure_read(lhs) && expr_is_pure_read(rhs)
        }
        IrCondition::IsNull { expr, .. } => expr_is_pure_read(expr),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => cond_is_pure(a) && cond_is_pure(b),
    }
}

fn expr_may_mutate_heap(e: &IrExpr) -> bool {
    match e {
        IrExpr::Invoke { .. }
        | IrExpr::NewExternal { .. }
        | IrExpr::NewObject { .. }
        | IrExpr::PostIncField { .. }
        | IrExpr::PostIncStatic { .. } => true,
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => expr_may_mutate_heap(lhs) || expr_may_mutate_heap(rhs),
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_may_mutate_heap(operand),
        IrExpr::MultiANewArray { dims, .. }
        | IrExpr::ArrayInit { elements: dims, .. }
        | IrExpr::StringConcat(dims) => dims.iter().any(expr_may_mutate_heap),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            cond_may_mutate_heap(cond)
                || expr_may_mutate_heap(then_expr)
                || expr_may_mutate_heap(else_expr)
        }
        _ => false,
    }
}

fn collect_postinc_written_expr(e: &IrExpr, out: &mut HashSet<LocalVar>) {
    match e {
        IrExpr::PostIncLocal { var, .. } => {
            out.insert(*var);
        }
        IrExpr::PostIncField {
            receiver: operand, ..
        }
        | IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => collect_postinc_written_expr(operand, out),
        IrExpr::BinOp { lhs, rhs, .. }
        | IrExpr::ArrayLoad {
            array: lhs,
            index: rhs,
            ..
        } => {
            collect_postinc_written_expr(lhs, out);
            collect_postinc_written_expr(rhs, out);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                collect_postinc_written_expr(r, out);
            }
            for a in args {
                collect_postinc_written_expr(a, out);
            }
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::StringConcat(args) => {
            for a in args {
                collect_postinc_written_expr(a, out);
            }
        }
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            collect_postinc_written_cond(cond, out);
            collect_postinc_written_expr(then_expr, out);
            collect_postinc_written_expr(else_expr, out);
        }
        _ => {}
    }
}

fn collect_postinc_written_cond(cond: &IrCondition, out: &mut HashSet<LocalVar>) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            collect_postinc_written_expr(lhs, out);
            collect_postinc_written_expr(rhs, out);
        }
        IrCondition::IsNull { expr, .. } => collect_postinc_written_expr(expr, out),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            collect_postinc_written_cond(a, out);
            collect_postinc_written_cond(b, out);
        }
    }
}

fn cond_may_mutate_heap(cond: &IrCondition) -> bool {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            expr_may_mutate_heap(lhs) || expr_may_mutate_heap(rhs)
        }
        IrCondition::IsNull { expr, .. } => expr_may_mutate_heap(expr),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            cond_may_mutate_heap(a) || cond_may_mutate_heap(b)
        }
    }
}

fn tighten_range(
    known: &mut HashMap<KnownKey, (i32, i32)>,
    key: KnownKey,
    new_lo: i32,
    new_hi: i32,
) {
    let (cur_lo, cur_hi) = known.get(&key).copied().unwrap_or((i32::MIN, i32::MAX));
    let lo = cur_lo.max(new_lo);
    let hi = cur_hi.min(new_hi);
    if lo <= hi {
        known.insert(key, (lo, hi));
    }
}

fn add_cond_facts(cond: &IrCondition, holds: bool, known: &mut HashMap<KnownKey, (i32, i32)>) {
    match cond {
        IrCondition::IntCmp { op, lhs, rhs } => {
            let eff_op = if holds { *op } else { op.invert() };
            let (key, cmp_op, c) =
                if let (Some(k), IrExpr::IntConst(v)) = (expr_to_known_key(lhs), rhs) {
                    (k, eff_op, *v)
                } else if let (IrExpr::IntConst(v), Some(k)) = (lhs, expr_to_known_key(rhs)) {
                    let flipped = match eff_op {
                        CmpOp::Eq => CmpOp::Eq,
                        CmpOp::Ne => CmpOp::Ne,
                        CmpOp::Lt => CmpOp::Gt,
                        CmpOp::Le => CmpOp::Ge,
                        CmpOp::Gt => CmpOp::Lt,
                        CmpOp::Ge => CmpOp::Le,
                    };
                    (k, flipped, *v)
                } else {
                    return;
                };
            match cmp_op {
                CmpOp::Eq => tighten_range(known, key, c, c),
                CmpOp::Lt if c > i32::MIN => tighten_range(known, key, i32::MIN, c - 1),
                CmpOp::Le => tighten_range(known, key, i32::MIN, c),
                CmpOp::Gt if c < i32::MAX => tighten_range(known, key, c + 1, i32::MAX),
                CmpOp::Ge => tighten_range(known, key, c, i32::MAX),
                _ => {}
            }
        }
        IrCondition::And(a, b) if holds => {
            add_cond_facts(a, true, known);
            add_cond_facts(b, true, known);
        }
        IrCondition::Or(a, b) if !holds => {
            add_cond_facts(a, false, known);
            add_cond_facts(b, false, known);
        }
        _ => {}
    }
}

fn collect_written_effect_ir(stmt: &IrStmt, out: &mut HashSet<LocalVar>, heap_mut: &mut bool) {
    match stmt {
        IrStmt::AssignLocal { dst, value } => {
            out.insert(*dst);
            collect_postinc_written_expr(value, out);
            if expr_may_mutate_heap(value) {
                *heap_mut = true;
            }
        }
        IrStmt::AssignTemp { value, .. } | IrStmt::AssignStackReg { value, .. } => {
            collect_postinc_written_expr(value, out);
            if expr_may_mutate_heap(value) {
                *heap_mut = true;
            }
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            collect_postinc_written_expr(receiver, out);
            collect_postinc_written_expr(value, out);
            *heap_mut = true;
        }
        IrStmt::PutStatic { value, .. }
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => {
            collect_postinc_written_expr(value, out);
            *heap_mut = true;
        }
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            collect_postinc_written_expr(array, out);
            collect_postinc_written_expr(index, out);
            collect_postinc_written_expr(value, out);
            *heap_mut = true;
        }
        IrStmt::Expr(e) => {
            collect_postinc_written_expr(e, out);
            if expr_may_mutate_heap(e) {
                *heap_mut = true;
            }
        }
    }
}

fn collect_written_effects(
    stmts: &[StructuredStmt],
    out: &mut HashSet<LocalVar>,
    heap_mut: &mut bool,
) {
    for s in stmts {
        match s {
            StructuredStmt::Ir(st) => collect_written_effect_ir(st, out, heap_mut),
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                if cond_may_mutate_heap(cond) {
                    *heap_mut = true;
                }
                collect_written_effects(then_body, out, heap_mut);
                collect_written_effects(else_body, out, heap_mut);
            }
            StructuredStmt::While { cond, body } | StructuredStmt::DoWhile { body, cond } => {
                if cond_may_mutate_heap(cond) {
                    *heap_mut = true;
                }
                collect_written_effects(body, out, heap_mut);
            }
            StructuredStmt::Loop { body } | StructuredStmt::Block(body) => {
                collect_written_effects(body, out, heap_mut)
            }
            StructuredStmt::Labeled { body, .. } => {
                collect_written_effects(std::slice::from_ref(body.as_ref()), out, heap_mut);
            }
            StructuredStmt::For {
                init,
                cond,
                step,
                body,
            } => {
                if cond_may_mutate_heap(cond) {
                    *heap_mut = true;
                }
                if let Some(st) = init {
                    collect_written_effect_ir(st, out, heap_mut);
                }
                if let Some(st) = step {
                    collect_written_effect_ir(st, out, heap_mut);
                }
                collect_written_effects(body, out, heap_mut);
            }
            StructuredStmt::Switch {
                expr,
                cases,
                default,
            } => {
                if expr_may_mutate_heap(expr) {
                    *heap_mut = true;
                }
                for (_, b) in cases {
                    collect_written_effects(b, out, heap_mut);
                }
                collect_written_effects(default, out, heap_mut);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                collect_written_effects(try_body, out, heap_mut);
                for c in catches {
                    collect_written_effects(&c.body, out, heap_mut);
                }
            }
            StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => {
                if expr_may_mutate_heap(e) {
                    *heap_mut = true;
                }
            }
            StructuredStmt::ReturnBool(c) => {
                if cond_may_mutate_heap(c) {
                    *heap_mut = true;
                }
            }
            _ => {}
        }
    }
}

fn polish_pass(stmts: &mut Vec<StructuredStmt>) {
    for s in stmts.iter_mut() {
        match s {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                polish_pass(then_body);
                polish_pass(else_body);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body } => {
                polish_pass(body);
                strip_trailing_continue_deep(body);
            }
            StructuredStmt::Block(body) => polish_pass(body),
            StructuredStmt::Labeled { body, .. } => match body.as_mut() {
                StructuredStmt::While { body, .. }
                | StructuredStmt::For { body, .. }
                | StructuredStmt::DoWhile { body, .. }
                | StructuredStmt::Loop { body } => {
                    polish_pass(body);
                    strip_trailing_continue_deep(body);
                }
                inner => for_each_child_body(inner, &mut polish_pass),
            },
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases.iter_mut() {
                    polish_pass(b);
                }
                polish_pass(default);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                polish_pass(try_body);
                for c in catches.iter_mut() {
                    polish_pass(&mut c.body);
                }
            }
            _ => {}
        }
    }

    // Pass 1: per-statement rewrites (guard flattening, staircase flipping, && folding, loop lifting)
    let mut out = Vec::with_capacity(stmts.len());
    for s in stmts.drain(..) {
        match s {
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } if !else_body.is_empty() && always_terminates(&then_body) => {
                let prefer_else_guard = always_terminates(&else_body)
                    && swap_exiting_arms(&cond, &then_body, &else_body);
                if prefer_else_guard {
                    out.push(StructuredStmt::If {
                        cond: cond.invert(),
                        then_body: else_body,
                        else_body: Vec::new(),
                    });
                    out.extend(then_body);
                } else {
                    out.push(StructuredStmt::If {
                        cond,
                        then_body,
                        else_body: Vec::new(),
                    });
                    out.extend(else_body);
                }
            }
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } if !then_body.is_empty() && always_terminates(&else_body) => {
                out.push(StructuredStmt::If {
                    cond: cond.invert(),
                    then_body: else_body,
                    else_body: Vec::new(),
                });
                out.extend(then_body);
            }
            // Flip inverted `if/else` staircase so emitter renders flat `else if (...)` chain!
            // Also flips when `else_body` is a single leaf `if (c) { ... }` (no else) and
            // `then_body` is a deeper chain (or equal depth with a negative condition).
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } if !else_body.is_empty()
                && matches!(then_body.as_slice(), [StructuredStmt::If { .. }])
                && (!matches!(else_body.as_slice(), [StructuredStmt::If { .. }])
                    || (matches!(
                        else_body.as_slice(),
                        [StructuredStmt::If {
                            else_body: inner_else,
                            ..
                        }] if inner_else.is_empty()
                    ) && (if_nesting_depth(&then_body) > if_nesting_depth(&else_body)
                        || (if_nesting_depth(&then_body) == if_nesting_depth(&else_body)
                            && cond_is_negative(&cond)
                            && !cond_is_negative(&cond.clone().invert()))))) =>
            {
                out.push(StructuredStmt::If {
                    cond: cond.invert(),
                    then_body: else_body,
                    else_body: then_body,
                });
            }
            // Flip negative non-staircase `if (a !== b) { X } else { Y }` -> `if (a === b) { Y } else { X }`
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } if !else_body.is_empty()
                && !matches!(else_body.as_slice(), [StructuredStmt::If { .. }])
                && cond_is_negative(&cond)
                && !cond_is_negative(&cond.clone().invert())
                && if_nesting_depth(&then_body) >= if_nesting_depth(&else_body) =>
            {
                out.push(StructuredStmt::If {
                    cond: cond.invert(),
                    then_body: else_body,
                    else_body: then_body,
                });
            }
            // Fold `if (a) { if (b) { X } }` -> `if (a && b) { X }`
            StructuredStmt::If {
                cond,
                mut then_body,
                else_body,
            } if else_body.is_empty()
                && matches!(
                    then_body.as_slice(),
                    [StructuredStmt::If { else_body: inner_else, .. }] if inner_else.is_empty()
                ) =>
            {
                if let StructuredStmt::If {
                    cond: inner_cond,
                    then_body: inner_then,
                    ..
                } = then_body.remove(0)
                {
                    out.push(StructuredStmt::If {
                        cond: IrCondition::And(Box::new(cond), Box::new(inner_cond)),
                        then_body: inner_then,
                        else_body: Vec::new(),
                    });
                }
            }
            StructuredStmt::Loop { mut body } => {
                strip_trailing_continue_deep(&mut body);

                // Pattern A: `while (true) { if (c) { loop_body } tail... }` where `tail...`
                // exits the loop without any `continue`/`break` inside it, and `loop_body`
                // actually loops (does not unconditionally terminate and has no `break`)
                // -> `while (c) { loop_body } tail...`
                let tail_is_clean_exit = body.len() >= 2
                    && matches!(
                        body.last(),
                        Some(
                            StructuredStmt::Return(_)
                                | StructuredStmt::ReturnBool(_)
                                | StructuredStmt::Throw(_)
                                | StructuredStmt::Break
                                | StructuredStmt::BreakLabel(_)
                                | StructuredStmt::ContinueLabel(_)
                        )
                    )
                    && !contains_continue_at_depth0(&body[1..])
                    && (body[1..] == [StructuredStmt::Break]
                        || !contains_break_at_depth0(&body[1..]));
                if tail_is_clean_exit
                    && matches!(
                        &body[0],
                        StructuredStmt::If { else_body, then_body, .. }
                            if else_body.is_empty()
                                && !matches!(
                                    then_body.last(),
                                    Some(
                                        StructuredStmt::Return(_)
                                            | StructuredStmt::ReturnBool(_)
                                            | StructuredStmt::Throw(_)
                                            | StructuredStmt::Break
                                            | StructuredStmt::BreakLabel(_)
                                            | StructuredStmt::ContinueLabel(_)
                                    )
                                )
                                && !contains_break_at_depth0(then_body)
                    )
                {
                    let tail = body.split_off(1);
                    if let StructuredStmt::If {
                        cond,
                        mut then_body,
                        ..
                    } = body.remove(0)
                    {
                        // If `then_body` can fall off its end into `tail`, falling off the end of
                        // `while (cond)` must break out to `tail` instead of looping back!
                        if !definitely_exits_or_continues(&then_body) {
                            then_body.push(StructuredStmt::Break);
                        }
                        strip_trailing_continue_deep(&mut then_body);
                        out.push(StructuredStmt::While {
                            cond,
                            body: then_body,
                        });
                        if tail.as_slice() != [StructuredStmt::Break] {
                            out.extend(tail);
                        }
                        continue;
                    }
                }

                // Pattern B: `while (true) { if (c) break; rest... }` -> `while (!c) { rest... }`
                let leading_break = matches!(
                    body.first(),
                    Some(StructuredStmt::If {
                        then_body,
                        else_body,
                        ..
                    }) if else_body.is_empty() && then_body.as_slice() == [StructuredStmt::Break]
                );
                if leading_break {
                    if let StructuredStmt::If { cond, .. } = body.remove(0) {
                        out.push(StructuredStmt::While {
                            cond: cond.invert(),
                            body,
                        });
                        continue;
                    }
                }

                // Pattern B2: `while (true) { if (c) { exit_tail... } rest... }` where `exit_tail`
                // exits the loop (ends in Return/ReturnBool/Throw/Break/BreakLabel/ContinueLabel
                // without inner depth-0 break/continue) and `rest` has no depth-0 `break`
                // -> `while (!c) { rest... } exit_tail...` (enables `for`-loop recovery and hoists
                // outer `continue $L` jumps out of inner loops so labels can be eliminated!)
                let leading_exit_tail = body.len() >= 2
                    && matches!(
                        body.first(),
                        Some(StructuredStmt::If {
                            then_body,
                            else_body,
                            ..
                        }) if else_body.is_empty()
                            && !then_body.is_empty()
                            && matches!(
                                then_body.last(),
                                Some(
                                    StructuredStmt::Return(_)
                                        | StructuredStmt::ReturnBool(_)
                                        | StructuredStmt::Throw(_)
                                        | StructuredStmt::Break
                                        | StructuredStmt::BreakLabel(_)
                                        | StructuredStmt::ContinueLabel(_)
                                )
                            )
                            && !contains_continue_at_depth0(then_body)
                            && !contains_break_at_depth0(&then_body[..then_body.len() - 1])
                            && (matches!(then_body.last(), Some(StructuredStmt::Break))
                                || !contains_break_at_depth0(then_body))
                    )
                    && !contains_break_at_depth0(&body[1..]);
                if leading_exit_tail {
                    if let StructuredStmt::If {
                        cond,
                        mut then_body,
                        ..
                    } = body.remove(0)
                    {
                        if matches!(then_body.last(), Some(StructuredStmt::Break)) {
                            then_body.pop();
                        }
                        out.push(StructuredStmt::While {
                            cond: cond.invert(),
                            body,
                        });
                        out.extend(then_body);
                        continue;
                    }
                }

                // Pattern C: `while (true) { body...; if (c) break; }` -> `do { body... } while (!c)`.
                // Not when `body` continues this loop: that goes back to the top of `while (true)`,
                // but to the condition of `do ... while`, which can leave the loop.
                let trailing_break = matches!(
                    body.last(),
                    Some(StructuredStmt::If {
                        then_body,
                        else_body,
                        ..
                    }) if else_body.is_empty() && then_body.as_slice() == [StructuredStmt::Break]
                );
                if trailing_break && body.len() >= 2 && !contains_continue_at_depth0(&body) {
                    if let Some(StructuredStmt::If { cond, .. }) = body.pop() {
                        out.push(StructuredStmt::DoWhile {
                            body,
                            cond: cond.invert(),
                        });
                        continue;
                    }
                }
                out.push(StructuredStmt::Loop { body });
            }
            StructuredStmt::Labeled { label, body } => {
                let mut inner = *body;
                if let StructuredStmt::Loop { mut body } = inner {
                    strip_trailing_continue_deep(&mut body);
                    // Only apply Pattern B / C (which keep the entire loop inside the label
                    // without hoisting an exit tail outside `label`).
                    let leading_break = matches!(
                        body.first(),
                        Some(StructuredStmt::If {
                            then_body,
                            else_body,
                            ..
                        }) if else_body.is_empty() && then_body.as_slice() == [StructuredStmt::Break]
                    );
                    if leading_break {
                        if let StructuredStmt::If { cond, .. } = body.remove(0) {
                            inner = StructuredStmt::While {
                                cond: cond.invert(),
                                body,
                            };
                        } else {
                            inner = StructuredStmt::Loop { body };
                        }
                    } else {
                        let trailing_break = matches!(
                            body.last(),
                            Some(StructuredStmt::If {
                                then_body,
                                else_body,
                                ..
                            }) if else_body.is_empty() && then_body.as_slice() == [StructuredStmt::Break]
                        );
                        // (as for an unlabeled loop: a `continue` of this loop, here also a
                        // `continue label` from an inner loop, must keep going back to the top)
                        if trailing_break
                            && body.len() >= 2
                            && !contains_continue_at_depth0(&body)
                            && !contains_continue_label(&body, label)
                        {
                            if let Some(StructuredStmt::If { cond, .. }) = body.pop() {
                                inner = StructuredStmt::DoWhile {
                                    body,
                                    cond: cond.invert(),
                                };
                            } else {
                                inner = StructuredStmt::Loop { body };
                            }
                        } else {
                            inner = StructuredStmt::Loop { body };
                        }
                    }
                }
                // Demote depth-0 `continue $L` / `break $L` targeting this very labeled loop
                // to plain `continue` / `break` so redundant labels drop away cleanly.
                match &mut inner {
                    StructuredStmt::While { body, .. }
                    | StructuredStmt::For { body, .. }
                    | StructuredStmt::DoWhile { body, .. }
                    | StructuredStmt::Loop { body } => {
                        demote_depth0_label_jumps(body, label, false);
                        strip_trailing_continue_deep(body);
                    }
                    StructuredStmt::Block(body) => {
                        while matches!(body.last(), Some(StructuredStmt::BreakLabel(l)) if *l == label)
                        {
                            body.pop();
                        }
                    }
                    _ => {}
                }
                if contains_label_jump(std::slice::from_ref(&inner), label) {
                    out.push(StructuredStmt::Labeled {
                        label,
                        body: Box::new(inner),
                    });
                } else if let StructuredStmt::Block(body) = inner {
                    out.extend(body);
                } else {
                    out.push(inner);
                }
            }
            other => out.push(other),
        }
    }

    // Pass 2: pairwise sequence rewrites (`||` guard merging, `for`-loop recovery, boolean return folding)
    let mut seq = Vec::with_capacity(out.len());
    let mut i = 0;
    while i < out.len() {
        // 2a. Merge consecutive identical terminating guards: `if (a) { X } if (b) { X }` -> `if (a || b) { X }`
        if i + 1 < out.len()
            && let (
                StructuredStmt::If {
                    cond: c1,
                    then_body: t1,
                    else_body: e1,
                },
                StructuredStmt::If {
                    cond: c2,
                    then_body: t2,
                    else_body: e2,
                },
            ) = (&out[i], &out[i + 1])
            && e1.is_empty()
            && e2.is_empty()
            && t1.len() <= 3
            && t1 == t2
            && always_terminates(t1)
        {
            seq.push(StructuredStmt::If {
                cond: IrCondition::Or(Box::new(c1.clone()), Box::new(c2.clone())),
                then_body: t1.clone(),
                else_body: Vec::new(),
            });
            i += 2;
            continue;
        }

        // 2b. Fold `if (c) { return false; } return true;` -> `return !c;` (and vice versa),
        //     and `if (c) { return d; } return true/false;` -> `return !c || d;` / `return c && d;`
        if i + 1 < out.len()
            && let (
                StructuredStmt::If {
                    cond,
                    then_body,
                    else_body,
                },
                StructuredStmt::Return(Some(IrExpr::IntConst(r2))),
            ) = (&out[i], &out[i + 1])
            && else_body.is_empty()
            && (*r2 == 0 || *r2 == 1)
        {
            if let [StructuredStmt::Return(Some(IrExpr::IntConst(r1)))] = then_body.as_slice()
                && ((*r1 == 0 && *r2 == 1) || (*r1 == 1 && *r2 == 0))
            {
                let ret_cond = if *r1 == 1 {
                    cond.clone()
                } else {
                    cond.clone().invert()
                };
                seq.push(StructuredStmt::ReturnBool(ret_cond));
                i += 2;
                continue;
            }
            if let [StructuredStmt::ReturnBool(d)] = then_body.as_slice() {
                let combined = if *r2 == 1 {
                    IrCondition::Or(Box::new(cond.clone().invert()), Box::new(d.clone()))
                } else {
                    IrCondition::And(Box::new(cond.clone()), Box::new(d.clone()))
                };
                seq.push(StructuredStmt::ReturnBool(combined));
                i += 2;
                continue;
            }
        }

        // 2c. Recover `for (init; cond; step) { body }`:
        //     `var = init; while (cond) { body...; var = step_expr; }` (when `body` has no `continue`)
        if i + 1 < out.len()
            && let (
                StructuredStmt::Ir(init_stmt @ IrStmt::AssignLocal { dst: init_var, .. }),
                StructuredStmt::While { cond, body },
            ) = (&out[i], &out[i + 1])
            && !body.is_empty()
            && let Some(StructuredStmt::Ir(step_stmt @ IrStmt::AssignLocal { dst: step_var, .. })) =
                body.last()
            && init_var == step_var
            && !contains_continue_at_depth0(&body[..body.len() - 1])
        {
            let for_body = body[..body.len() - 1].to_vec();
            seq.push(StructuredStmt::For {
                init: Some(Box::new(init_stmt.clone())),
                cond: cond.clone(),
                step: Some(Box::new(step_stmt.clone())),
                body: for_body,
            });
            i += 2;
            continue;
        }
        // 2c-labeled: same `for`-loop recovery for labeled outer loops `$L0: while (cond) { ... }`
        // Also handles outer `for` loops whose inner loops jump to the latch (`step_stmt; continue $L0;`):
        // if EVERY `continue $L0` is immediately preceded by `step_stmt`, strip that `step_stmt`
        // before each `continue $L0` and emit a clean `$L0: for (init; cond; step) { ... }`!
        if i + 1 < out.len()
            && let (
                StructuredStmt::Ir(init_stmt @ IrStmt::AssignLocal { dst: init_var, .. }),
                StructuredStmt::Labeled { label, body: boxed },
            ) = (&out[i], &out[i + 1])
            && let StructuredStmt::While { cond, body } = boxed.as_ref()
            && !body.is_empty()
            && let Some(StructuredStmt::Ir(step_stmt @ IrStmt::AssignLocal { dst: step_var, .. })) =
                body.last()
            && init_var == step_var
            && !contains_continue_at_depth0(&body[..body.len() - 1])
            && (!contains_continue_label(&body[..body.len() - 1], *label)
                || all_continue_labels_preceded_by(&body[..body.len() - 1], *label, step_stmt))
        {
            let mut for_body = body[..body.len() - 1].to_vec();
            strip_step_before_continue_label(&mut for_body, *label, step_stmt);
            seq.push(StructuredStmt::Labeled {
                label: *label,
                body: Box::new(StructuredStmt::For {
                    init: Some(Box::new(init_stmt.clone())),
                    cond: cond.clone(),
                    step: Some(Box::new(step_stmt.clone())),
                    body: for_body,
                }),
            });
            i += 2;
            continue;
        }

        // 2c-stack-return: collapse adjacent `$sN = val; return $sN;` (and `$sN = pure_val; monitorExit(m); return $sN;`)
        // that landed across a `try`-exit / `monitorExit` block boundary.
        if i + 1 < out.len()
            && let StructuredStmt::Ir(IrStmt::AssignStackReg { reg, value, .. }) = &out[i]
        {
            let collapsed = match &out[i + 1] {
                StructuredStmt::Return(Some(IrExpr::StackReg(r, _))) if r == reg => {
                    Some(StructuredStmt::Return(Some(value.clone())))
                }
                StructuredStmt::Return(Some(IrExpr::CheckCast { expr, target })) if matches!(expr.as_ref(), IrExpr::StackReg(r, _) if r == reg) => {
                    Some(StructuredStmt::Return(Some(IrExpr::CheckCast {
                        expr: Box::new(value.clone()),
                        target: target.clone(),
                    })))
                }
                StructuredStmt::ReturnBool(IrCondition::IntCmp { op, lhs, rhs })
                    if matches!(lhs, IrExpr::StackReg(r, _) if r == reg)
                        && !matches!(rhs, IrExpr::StackReg(r, _) if r == reg) =>
                {
                    Some(StructuredStmt::ReturnBool(IrCondition::IntCmp {
                        op: *op,
                        lhs: value.clone(),
                        rhs: rhs.clone(),
                    }))
                }
                _ => None,
            };
            if let Some(ret_stmt) = collapsed {
                seq.push(ret_stmt);
                i += 2;
                continue;
            }
        }
        if i + 2 < out.len()
            && let (
                StructuredStmt::Ir(IrStmt::AssignStackReg { reg, value, .. }),
                StructuredStmt::Ir(mon @ IrStmt::MonitorExit(_)),
            ) = (&out[i], &out[i + 1])
            && matches!(
                value,
                IrExpr::Null
                    | IrExpr::IntConst(_)
                    | IrExpr::LongConst(_)
                    | IrExpr::FloatConst(_)
                    | IrExpr::DoubleConst(_)
                    | IrExpr::StringConst(_)
                    | IrExpr::This(_)
                    | IrExpr::Local(_, _)
                    | IrExpr::Temp(_, _)
            )
        {
            let collapsed = match &out[i + 2] {
                StructuredStmt::Return(Some(IrExpr::StackReg(r, _))) if r == reg => {
                    Some(StructuredStmt::Return(Some(value.clone())))
                }
                StructuredStmt::Return(Some(IrExpr::CheckCast { expr, target })) if matches!(expr.as_ref(), IrExpr::StackReg(r, _) if r == reg) => {
                    Some(StructuredStmt::Return(Some(IrExpr::CheckCast {
                        expr: Box::new(value.clone()),
                        target: target.clone(),
                    })))
                }
                StructuredStmt::ReturnBool(IrCondition::IntCmp { op, lhs, rhs })
                    if matches!(lhs, IrExpr::StackReg(r, _) if r == reg)
                        && !matches!(rhs, IrExpr::StackReg(r, _) if r == reg) =>
                {
                    Some(StructuredStmt::ReturnBool(IrCondition::IntCmp {
                        op: *op,
                        lhs: value.clone(),
                        rhs: rhs.clone(),
                    }))
                }
                _ => None,
            };
            if let Some(ret_stmt) = collapsed {
                seq.push(StructuredStmt::Ir(mon.clone()));
                seq.push(ret_stmt);
                i += 3;
                continue;
            }
        }

        // 2c-try-return: sink `try { ...; $s0 = val; } catch { ...terminate } return $s0;`
        // into `try { ...; return val; } catch { ...terminate }` when every catch terminates,
        // eliminating cross-`try` `$s0` return spills (e.g. async `synchronized` methods).
        if i + 1 < out.len()
            && let StructuredStmt::TryCatch { try_body, catches } = &out[i]
            && !catches.is_empty()
            && catches.iter().all(|c| always_terminates(&c.body))
            && let Some(StructuredStmt::Ir(IrStmt::AssignStackReg { reg, value, .. })) =
                try_body.last()
        {
            let sunk_ret = match &out[i + 1] {
                StructuredStmt::Return(Some(IrExpr::StackReg(r, _))) if r == reg => {
                    Some(StructuredStmt::Return(Some(value.clone())))
                }
                StructuredStmt::Return(Some(IrExpr::CheckCast { expr, target })) if matches!(expr.as_ref(), IrExpr::StackReg(r, _) if r == reg) => {
                    Some(StructuredStmt::Return(Some(IrExpr::CheckCast {
                        expr: Box::new(value.clone()),
                        target: target.clone(),
                    })))
                }
                StructuredStmt::ReturnBool(IrCondition::IntCmp { op, lhs, rhs })
                    if matches!(lhs, IrExpr::StackReg(r, _) if r == reg)
                        && !matches!(rhs, IrExpr::StackReg(r, _) if r == reg) =>
                {
                    Some(StructuredStmt::ReturnBool(IrCondition::IntCmp {
                        op: *op,
                        lhs: value.clone(),
                        rhs: rhs.clone(),
                    }))
                }
                _ => None,
            };
            if let Some(ret_stmt) = sunk_ret {
                let mut new_try = try_body[..try_body.len() - 1].to_vec();
                new_try.push(ret_stmt);
                seq.push(StructuredStmt::TryCatch {
                    try_body: new_try,
                    catches: catches.clone(),
                });
                i += 2;
                continue;
            }
        }

        // 2d. Unwind negative guard-clause staircases:
        //     `if (c) { <deep terminating chain> } <shallow terminating leaf>`
        //     -> `if (!c) { <shallow leaf> } <deep chain flattened>`
        //     Turns 6-deep `if (v !== 2) { if (v !== 3) { if (v < 40 || v >= 50) ... } } leaf; continue;`
        //     into flat 1-level `if (v === 2) { leaf; continue; } if (v === 3) ... if (v >= 40 && v < 50) ...`
        if i + 1 < out.len()
            && let StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } = &out[i]
            && else_body.is_empty()
            && definitely_exits_or_continues(then_body)
            && definitely_exits_or_continues(&out[i + 1..])
        {
            let tail = &out[i + 1..];
            if swap_exiting_arms(cond, then_body, tail) {
                seq.push(StructuredStmt::If {
                    cond: cond.clone().invert(),
                    then_body: tail.to_vec(),
                    else_body: Vec::new(),
                });
                seq.extend(then_body.iter().cloned());
                break;
            }
        }

        seq.push(out[i].clone());
        i += 1;
    }

    *stmts = seq;
}

/// Whether `if (c) { a } else { b }` (or a guard `if (c) { a }` and the statements `b` after it),
/// where both leave, reads better as `if (!c) { b } a`. A deeper `a` flattens below a shallow
/// guard. An `a` that goes round the loop again is the rest of the body after a guard that
/// leaves it: `if (hit) { found = 1; break; } i += 128;`, where the `continue` drops and the step
/// can become the `for` update. Otherwise a negative test turns positive.
fn swap_exiting_arms(cond: &IrCondition, a: &[StructuredStmt], b: &[StructuredStmt]) -> bool {
    let (depth_a, depth_b) = (if_nesting_depth(a), if_nesting_depth(b));
    if depth_a != depth_b {
        return depth_a > depth_b;
    }
    let loops_on = |s: &[StructuredStmt]| matches!(s.last(), Some(StructuredStmt::Continue));
    if loops_on(a) != loops_on(b) {
        return loops_on(a);
    }
    cond_is_negative(cond) && !cond_is_negative(&cond.clone().invert()) && a.len() >= b.len()
}

fn if_nesting_depth(stmts: &[StructuredStmt]) -> usize {
    let mut best = 0;
    for s in stmts {
        let d = match s {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => 1 + if_nesting_depth(then_body).max(if_nesting_depth(else_body)),
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => if_nesting_depth(body),
            StructuredStmt::Labeled { body, .. } => {
                if_nesting_depth(std::slice::from_ref(body.as_ref()))
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                let mut m = if_nesting_depth(try_body);
                for c in catches {
                    m = m.max(if_nesting_depth(&c.body));
                }
                m
            }
            _ => 0,
        };
        best = best.max(d);
    }
    best
}

fn cond_is_negative(cond: &IrCondition) -> bool {
    match cond {
        IrCondition::IntCmp { op: CmpOp::Ne, .. } => true,
        IrCondition::RefCmp { eq: false, .. } => true,
        IrCondition::IsNull { is_null: false, .. } => true,
        IrCondition::Or(_, _) => true,
        _ => false,
    }
}

/// Converts trailing chains of `if (c1) { B1; continue; } if (c2) { B2; continue; } ... tail`
/// at the end of loop bodies into idiomatic `if (c1) { B1 } else if (c2) { B2 } ... else { tail }`
/// without `continue;` noise.
fn fold_loop_else_if_chains(stmts: &mut Vec<StructuredStmt>) {
    for s in stmts.iter_mut() {
        match s {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                fold_loop_else_if_chains(then_body);
                fold_loop_else_if_chains(else_body);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body } => {
                fold_loop_else_if_chains(body);
                fold_trailing_continue_ifs(body);
            }
            StructuredStmt::Block(body) => fold_loop_else_if_chains(body),
            StructuredStmt::Labeled { body, .. } => match body.as_mut() {
                StructuredStmt::While { body, .. }
                | StructuredStmt::For { body, .. }
                | StructuredStmt::DoWhile { body, .. }
                | StructuredStmt::Loop { body } => {
                    fold_loop_else_if_chains(body);
                    fold_trailing_continue_ifs(body);
                }
                inner => for_each_child_body(inner, &mut fold_loop_else_if_chains),
            },
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases.iter_mut() {
                    fold_loop_else_if_chains(b);
                }
                fold_loop_else_if_chains(default);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                fold_loop_else_if_chains(try_body);
                for c in catches.iter_mut() {
                    fold_loop_else_if_chains(&mut c.body);
                }
            }
            _ => {}
        }
    }
}

/// `else { if (c) { X; return; } rest }` -> `else if (c) { X } else { rest }`. An arm that
/// always exits lets the statements after it be the next `else`, so a dispatch chain the guard
/// flattening split apart (`else { if (op == 40) { ...; return; } if (op == 41) ... }`) reads as
/// one `if / else if` chain again. Only inside an `else`: a method body after a guard clause
/// stays flat. The arm keeps its exit unless the chain ends the method (`tail`), where a bare
/// `return;` is redundant.
fn fold_else_exit_chains(stmts: &mut [StructuredStmt], tail: bool) {
    // A statement ends the method when only bare `return;`s follow it (the emitter drops the
    // method's final one).
    let ends = stmts
        .iter()
        .rposition(|s| !matches!(s, StructuredStmt::Return(None)))
        .unwrap_or(0);
    for (i, s) in stmts.iter_mut().enumerate() {
        let tail = tail && i >= ends;
        if let StructuredStmt::If {
            then_body,
            else_body,
            ..
        } = s
        {
            chain_exiting_arm(else_body, tail);
            fold_else_exit_chains(then_body, tail);
            fold_else_exit_chains(else_body, tail);
        } else {
            for_each_child_body(s, &mut |body| fold_else_exit_chains(body, false));
        }
    }
}

fn chain_exiting_arm(body: &mut Vec<StructuredStmt>, tail: bool) {
    let Some(StructuredStmt::If {
        then_body,
        else_body,
        ..
    }) = body.first()
    else {
        return;
    };
    // `if (c) { return; }` alone would leave an empty `else if (c) {}`, and
    // `if (c) { X; break; } break;` reads better as the shared tail `if (c) { X } break;`.
    if !else_body.is_empty()
        || then_body.len() < 2
        || !always_terminates(then_body)
        || body[1..] == then_body[then_body.len() - 1..]
    {
        return;
    }
    let rest = body.split_off(1);
    if let Some(StructuredStmt::If {
        then_body,
        else_body,
        ..
    }) = body.first_mut()
    {
        if tail && matches!(then_body.last(), Some(StructuredStmt::Return(None))) {
            then_body.pop();
        }
        *else_body = rest;
    }
}

/// `if (c) { X; return; } if (d) { Y }` where the method ends -> `if (c) { X } else if (d) { Y }`:
/// the `return;` only skipped the `if` after it, so the two read as the one chain they were
/// (`if (encoding == 0) { ... } else if (encoding == 1) { ... }`), and a run of such guards before
/// a last `if` folds into one `if / else if` chain. Only where that `if` is all that is left: a
/// guard before other statements stays a guard. The arms keep their `return;` for what reads the
/// statements (an arm that leaves); the emitter leaves it out where the method ends. "Where the
/// method ends" follows the emitter: through `if` arms, `try` bodies and catches but `finally`.
///
/// A bare `if (c) { return; }` there only skipped the statements after it, which were the body of
/// an `if (!c)` whose jump to the end the obfuscator turned into a `return;`. It becomes that `if`
/// again when the `if` before it tests the same value (`if (op == 140) { ...; return; }
/// if (op != 249) { return; } ...` -> `... else if (op == 249) { ... }`), and anywhere in an arm
/// (`arm`: a body of an `if` with an `else`, or of the `if` that ends one), where leaving early
/// reads as a jump out of the chain (`if (x <= 32767) { return; } x -= 65536;` ->
/// `if (x > 32767) { x -= 65536; }`). In an arm a guard with a body takes the rest as its `else`
/// the same way (`if (!(o instanceof Animated)) { change(); return; } animate();` ->
/// `if (...) { change(); } else { animate(); }`).
fn chain_guards_at_the_end(stmts: &mut Vec<StructuredStmt>, arm: bool) {
    // `if (c) { return; }` alone would leave an empty `if (c) {} else if (d)`.
    fn guard(s: &StructuredStmt) -> bool {
        matches!(s, StructuredStmt::If { then_body, else_body, .. }
            if else_body.is_empty()
                && then_body.len() >= 2
                && matches!(then_body.last(), Some(StructuredStmt::Return(None))))
    }
    fn bare(s: &StructuredStmt) -> bool {
        matches!(s, StructuredStmt::If { then_body, else_body, .. }
            if else_body.is_empty() && matches!(then_body[..], [StructuredStmt::Return(None)]))
    }
    fn same_subject(prev: &StructuredStmt, next: &StructuredStmt) -> bool {
        let (StructuredStmt::If { cond: a, .. }, StructuredStmt::If { cond: b, .. }) = (prev, next)
        else {
            return false;
        };
        compared_subject(a).is_some_and(|s| compared_subject(b) == Some(s))
    }
    let Some(mut end) = stmts
        .iter()
        .rposition(|s| !matches!(s, StructuredStmt::Return(None)))
    else {
        return;
    };
    // From the last, so each `if` made holds no guard of this body. A guard that already ends
    // with the statements after it (structuring copied them in) just loses the copy:
    // `if (c) { A; T; return; } T` -> `if (c) { A } T`.
    let mut limit = end;
    loop {
        let found = if arm {
            stmts[..limit].iter().rposition(|s| bare(s) || guard(s))
        } else {
            (1..limit)
                .rev()
                .find(|&b| bare(&stmts[b]) && same_subject(&stmts[b - 1], &stmts[b]))
        };
        let Some(b) = found else { break };
        limit = b;
        let mut rest: Vec<StructuredStmt> = stmts.drain(b + 1..=end).collect();
        let is_bare = bare(&stmts[b]);
        if let StructuredStmt::If {
            cond,
            then_body,
            else_body,
        } = &mut stmts[b]
        {
            let kept = then_body.len() - 1;
            if is_bare {
                *cond = cond.clone().invert();
                *then_body = std::mem::take(&mut rest);
            } else if kept > rest.len() && then_body[kept - rest.len()..kept] == rest[..] {
                then_body.truncate(kept - rest.len());
            } else {
                *else_body = std::mem::take(&mut rest);
            }
        }
        end = b + rest.len();
        stmts.splice(b + 1..b + 1, rest);
        if !arm {
            break;
        }
    }
    while end > 0 && matches!(stmts[end], StructuredStmt::If { .. }) && guard(&stmts[end - 1]) {
        let next = stmts.remove(end);
        end -= 1;
        if let StructuredStmt::If { else_body, .. } = &mut stmts[end] {
            *else_body = vec![next];
        }
    }
    match &mut stmts[end] {
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => {
            let arm = arm || !else_body.is_empty();
            chain_guards_at_the_end(then_body, arm);
            chain_guards_at_the_end(else_body, true);
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            chain_guards_at_the_end(try_body, arm);
            for c in catches
                .iter_mut()
                .filter(|c| c.catch_type.as_deref() != Some(FINALLY_CATCH))
            {
                chain_guards_at_the_end(&mut c.body, arm);
            }
        }
        _ => {}
    }
}

/// The value an `if` compares with constants: `op` in `op == 3` or `op >= 30 && op < 35`.
fn compared_subject(cond: &IrCondition) -> Option<KnownKey> {
    match cond {
        IrCondition::IntCmp {
            lhs: x,
            rhs: IrExpr::IntConst(_),
            ..
        }
        | IrCondition::IntCmp {
            lhs: IrExpr::IntConst(_),
            rhs: x,
            ..
        } => expr_to_known_key(x),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            let s = compared_subject(a)?;
            (compared_subject(b)? == s).then_some(s)
        }
        _ => None,
    }
}

fn is_continue_if(s: &StructuredStmt) -> bool {
    matches!(
        s,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } if else_body.is_empty() && matches!(then_body.last(), Some(StructuredStmt::Continue))
    )
}

fn fold_trailing_continue_ifs(body: &mut Vec<StructuredStmt>) {
    if let Some(StructuredStmt::If {
        then_body,
        else_body,
        ..
    }) = body.last_mut()
    {
        if !then_body.is_empty() {
            fold_trailing_continue_ifs(then_body);
        }
        if !else_body.is_empty() {
            fold_trailing_continue_ifs(else_body);
        }
    }
    if body.len() < 2 {
        return;
    }
    // Find the last `if (...) { ... continue; }` statement in `body`
    let Some(last_cif) = body.iter().rposition(is_continue_if) else {
        return;
    };
    // Make sure the tail after `last_cif` (which becomes the final `else` block) is non-empty
    // and doesn't contain early `if (...) return/break` guards that look cleaner outside `else`.
    // Walk backwards from `last_cif` to find the contiguous run of `continue`-ending `if`s.
    let mut first_cif = last_cif;
    while first_cif > 0 && is_continue_if(&body[first_cif - 1]) {
        first_cif -= 1;
    }
    let count = last_cif - first_cif + 1;
    let tail_len = body.len() - (last_cif + 1);
    // Only fold when there are at least 2 `continue`-if arms (or 1 arm + small else tail)
    if count < 2 && !(count == 1 && tail_len >= 1 && tail_len <= 4) {
        return;
    }

    let mut tail = body.split_off(last_cif + 1);
    strip_trailing_continue_deep(&mut tail);

    let mut cur_else = tail;
    for _ in 0..count {
        if let Some(StructuredStmt::If {
            cond,
            mut then_body,
            ..
        }) = body.pop()
        {
            strip_trailing_continue_deep(&mut then_body);
            cur_else = vec![StructuredStmt::If {
                cond,
                then_body,
                else_body: cur_else,
            }];
        }
    }
    body.extend(cur_else);
    if let Some(StructuredStmt::If {
        then_body,
        else_body,
        ..
    }) = body.last_mut()
    {
        if !then_body.is_empty() {
            fold_trailing_continue_ifs(then_body);
        }
        if !else_body.is_empty() {
            fold_trailing_continue_ifs(else_body);
        }
    }
}

/// Extracts `(pure_lhs, Vec<ne_const>)` if `cond` is a pure conjunction of `X != C_i` comparisons
/// on the same pure integer expression `X`.
fn extract_ne_conjunction(cond: &IrCondition) -> Option<(&IrExpr, Vec<i32>)> {
    match cond {
        IrCondition::IntCmp {
            op: CmpOp::Ne,
            lhs,
            rhs: IrExpr::IntConst(c),
        } if is_pure_atom_for_cfg(lhs) => Some((lhs, vec![*c])),
        IrCondition::IntCmp {
            op: CmpOp::Ne,
            lhs: IrExpr::IntConst(c),
            rhs,
        } if is_pure_atom_for_cfg(rhs) => Some((rhs, vec![*c])),
        IrCondition::And(a, b) => {
            let (la, mut ca) = extract_ne_conjunction(a)?;
            let (lb, cb) = extract_ne_conjunction(b)?;
            if la == lb {
                ca.extend(cb);
                Some((la, ca))
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Returns true if `cond` is a pure disjunction of `target == K_j` comparisons on `target`
/// where every `K_j` is distinct from all `excluded` constants (so `cond` strictly implies
/// `target != excluded_i` for every `i`).
fn cond_eq_disjunction_disjoint_from(
    cond: &IrCondition,
    target: &IrExpr,
    excluded: &[i32],
) -> bool {
    match cond {
        IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs,
            rhs: IrExpr::IntConst(k),
        } if lhs == target => !excluded.contains(k),
        IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: IrExpr::IntConst(k),
            rhs,
        } if rhs == target => !excluded.contains(k),
        IrCondition::Or(a, b) => {
            cond_eq_disjunction_disjoint_from(a, target, excluded)
                && cond_eq_disjunction_disjoint_from(b, target, excluded)
        }
        _ => false,
    }
}

fn is_pure_atom_for_cfg(expr: &IrExpr) -> bool {
    matches!(
        expr,
        IrExpr::Local(_, _) | IrExpr::Temp(_, _) | IrExpr::StackReg(_, _)
    )
}

/// Flattens nested negated-guard staircases produced when empty branches (e.g. stripped write-only
/// fields) sit inside an `if / else if` decoder chain:
/// - `if (x != C) { if (x == K) { A } else { B } }` (when `K != C`)
///   -> `if (x == K) { A } else if (x != C) { B }`
/// - `if (A) { if (B) { S } }` (both empty `else`)
///   -> `if (A && B) { S }`
fn flatten_disjoint_ne_guards_in_stmts(stmts: &mut Vec<StructuredStmt>) {
    for s in stmts.iter_mut() {
        match s {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                flatten_disjoint_ne_guards_in_stmts(then_body);
                flatten_disjoint_ne_guards_in_stmts(else_body);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => flatten_disjoint_ne_guards_in_stmts(body),
            StructuredStmt::Labeled { body, .. } => {
                for_each_child_body(body, &mut flatten_disjoint_ne_guards_in_stmts)
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases.iter_mut() {
                    flatten_disjoint_ne_guards_in_stmts(b);
                }
                flatten_disjoint_ne_guards_in_stmts(default);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                flatten_disjoint_ne_guards_in_stmts(try_body);
                for c in catches.iter_mut() {
                    flatten_disjoint_ne_guards_in_stmts(&mut c.body);
                }
            }
            _ => {}
        }

        // Fixed-point local rewrite on `s` if it is an `If` with empty `else_body` wrapping a single `If`
        loop {
            let rewrite_kind = match s {
                StructuredStmt::If {
                    cond,
                    then_body,
                    else_body,
                } if else_body.is_empty() && then_body.len() == 1 => match &then_body[0] {
                    StructuredStmt::If {
                        cond: inner_cond,
                        else_body: inner_else,
                        ..
                    } if inner_else.is_empty() => 1u8,
                    StructuredStmt::If {
                        cond: inner_cond, ..
                    } => {
                        if let Some((target, excluded)) = extract_ne_conjunction(cond)
                            && cond_eq_disjunction_disjoint_from(inner_cond, target, &excluded)
                        {
                            2u8
                        } else {
                            0u8
                        }
                    }
                    _ => 0u8,
                },
                _ => 0u8,
            };

            if rewrite_kind == 0 {
                break;
            }

            let StructuredStmt::If {
                cond,
                mut then_body,
                else_body,
            } = std::mem::replace(s, StructuredStmt::Continue)
            else {
                unreachable!()
            };
            let StructuredStmt::If {
                cond: inner_cond,
                then_body: inner_then,
                else_body: inner_else,
            } = then_body.pop().unwrap()
            else {
                unreachable!()
            };

            if rewrite_kind == 1 {
                *s = StructuredStmt::If {
                    cond: IrCondition::And(Box::new(cond), Box::new(inner_cond)),
                    then_body: inner_then,
                    else_body,
                };
            } else {
                let mut new_else = if inner_else.is_empty() {
                    Vec::new()
                } else {
                    vec![StructuredStmt::If {
                        cond,
                        then_body: inner_else,
                        else_body: Vec::new(),
                    }]
                };
                flatten_disjoint_ne_guards_in_stmts(&mut new_else);
                *s = StructuredStmt::If {
                    cond: inner_cond,
                    then_body: inner_then,
                    else_body: new_else,
                };
                break;
            }
        }
    }
}

/// Normalizes `if / else if / else` chains to recover idiomatic range guards (`v >= 40 && v < 50`)
/// when an earlier arm and the final `else` share the same fallback body (e.g. unrecognized opcode).
fn normalize_else_if_ranges_in_stmts(stmts: &mut Vec<StructuredStmt>) {
    for s in stmts.iter_mut() {
        match s {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                normalize_else_if_ranges_in_stmts(then_body);
                normalize_else_if_ranges_in_stmts(else_body);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => normalize_else_if_ranges_in_stmts(body),
            StructuredStmt::Labeled { body, .. } => {
                for_each_child_body(body, &mut normalize_else_if_ranges_in_stmts)
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases.iter_mut() {
                    normalize_else_if_ranges_in_stmts(b);
                }
                normalize_else_if_ranges_in_stmts(default);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                normalize_else_if_ranges_in_stmts(try_body);
                for c in catches.iter_mut() {
                    normalize_else_if_ranges_in_stmts(&mut c.body);
                }
            }
            _ => {}
        }
        if matches!(s, StructuredStmt::If { else_body, .. } if !else_body.is_empty()) {
            normalize_single_else_if_chain(s);
        }
    }
}

fn extract_upper_bound(cond: &IrCondition) -> Option<(IrExpr, bool, i32)> {
    // Returns `(lhs_expr, inclusive, bound)` for `expr < C` or `expr <= C` where `expr` is pure
    if let IrCondition::IntCmp { op, lhs, rhs } = cond
        && expr_is_pure_read(lhs)
        && let IrExpr::IntConst(c) = rhs
    {
        match op {
            CmpOp::Lt => return Some((lhs.clone(), false, *c)),
            CmpOp::Le => return Some((lhs.clone(), true, *c)),
            _ => {}
        }
    }
    None
}

fn normalize_single_else_if_chain(stmt: &mut StructuredStmt) {
    // Flatten chain into `(arms, final_else)`
    let mut arms: Vec<(IrCondition, Vec<StructuredStmt>)> = Vec::new();
    let mut cur = std::mem::replace(stmt, StructuredStmt::Break);
    let mut final_else;
    loop {
        match cur {
            StructuredStmt::If {
                cond,
                then_body,
                mut else_body,
            } => {
                arms.push((cond, then_body));
                if else_body.len() == 1 && matches!(else_body[0], StructuredStmt::If { .. }) {
                    cur = else_body.remove(0);
                } else {
                    final_else = else_body;
                    break;
                }
            }
            other => {
                final_else = vec![other];
                break;
            }
        }
    }

    // Step 1: If the last arm's body matches an earlier arm's body (while `final_else` does NOT),
    // flip the last arm so the shared fallback body sits cleanly in `else { ... }`!
    if arms.len() >= 2 && !final_else.is_empty() {
        let last_idx = arms.len() - 1;
        let last_matches_earlier = arms[..last_idx].iter().any(|(_, b)| *b == arms[last_idx].1);
        if last_matches_earlier && arms[last_idx].1 != final_else {
            let (last_cond, last_body) = arms.pop().unwrap();
            arms.push((last_cond.invert(), final_else));
            final_else = last_body;
        }
    }

    // Step 2: If arm `i` is `v < K0` with `arms[i].1 == final_else` and all remaining arms `j > i`
    // are strictly increasing upper bounds `v < K_j` on the same pure `v`, drop arm `i` and
    // rewrite each arm `j` into `v >= K_{j-1} && v < K_j`!
    if !final_else.is_empty() && arms.len() >= 2 {
        'outer: for i in 0..(arms.len() - 1) {
            if arms[i].1 != final_else {
                continue;
            }
            let Some((var_expr, inc0, bound0)) = extract_upper_bound(&arms[i].0) else {
                continue;
            };
            let mut bounds: Vec<(bool, i32)> = vec![(inc0, bound0)];
            for j in (i + 1)..arms.len() {
                let Some((vj, incj, bj)) = extract_upper_bound(&arms[j].0) else {
                    continue 'outer;
                };
                if vj != var_expr || bj <= bounds.last().unwrap().1 {
                    continue 'outer;
                }
                bounds.push((incj, bj));
            }
            // Rewrite arms `(i+1)..` with explicit `[lo, hi)` range conditions and remove arm `i`!
            for k in 1..bounds.len() {
                let (prev_inc, prev_b) = bounds[k - 1];
                let (cur_inc, cur_b) = bounds[k];
                let lo_cond = IrCondition::IntCmp {
                    op: if prev_inc { CmpOp::Gt } else { CmpOp::Ge },
                    lhs: var_expr.clone(),
                    rhs: IrExpr::IntConst(prev_b),
                };
                let hi_cond = IrCondition::IntCmp {
                    op: if cur_inc { CmpOp::Le } else { CmpOp::Lt },
                    lhs: var_expr.clone(),
                    rhs: IrExpr::IntConst(cur_b),
                };
                arms[i + k].0 = IrCondition::And(Box::new(lo_cond), Box::new(hi_cond));
            }
            arms.remove(i);
            break;
        }
    }

    // Rebuild nested `StructuredStmt::If`
    let mut acc = final_else;
    for (cond, then_body) in arms.into_iter().rev() {
        acc = vec![StructuredStmt::If {
            cond,
            then_body,
            else_body: acc,
        }];
    }
    *stmt = acc.remove(0);
}

/// Strips redundant trailing `Continue` statements from a loop body, including at the end of
/// tail `If`/`Else`/`TryCatch` branches where control would naturally loop anyway.
fn strip_trailing_continue_deep(body: &mut Vec<StructuredStmt>) {
    while matches!(body.last(), Some(StructuredStmt::Continue)) {
        body.pop();
    }
    if let Some(last) = body.last_mut() {
        match last {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                strip_trailing_continue_deep(then_body);
                strip_trailing_continue_deep(else_body);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                strip_trailing_continue_deep(try_body);
                for c in catches.iter_mut() {
                    strip_trailing_continue_deep(&mut c.body);
                }
            }
            _ => {}
        }
    }
}

fn contains_break_at_depth0(stmts: &[StructuredStmt]) -> bool {
    for s in stmts {
        match s {
            StructuredStmt::Break => return true,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if contains_break_at_depth0(then_body) || contains_break_at_depth0(else_body) {
                    return true;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if contains_break_at_depth0(try_body)
                    || catches.iter().any(|c| contains_break_at_depth0(&c.body))
                {
                    return true;
                }
            }
            // Don't recurse into inner loops or switches (their breaks target themselves)
            _ => {}
        }
    }
    false
}

fn contains_continue_at_depth0(stmts: &[StructuredStmt]) -> bool {
    for s in stmts {
        match s {
            StructuredStmt::Continue => return true,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if contains_continue_at_depth0(then_body) || contains_continue_at_depth0(else_body)
                {
                    return true;
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                if cases.iter().any(|(_, b)| contains_continue_at_depth0(b))
                    || contains_continue_at_depth0(default)
                {
                    return true;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if contains_continue_at_depth0(try_body)
                    || catches.iter().any(|c| contains_continue_at_depth0(&c.body))
                {
                    return true;
                }
            }
            // Don't recurse into inner loops
            _ => {}
        }
    }
    false
}

/// Demotes depth-0 `ContinueLabel(label)` -> `Continue` and (outside switches)
/// `BreakLabel(label)` -> `Break` directly inside a labeled loop's body.
fn demote_depth0_label_jumps(stmts: &mut [StructuredStmt], label: u32, in_switch: bool) {
    for s in stmts.iter_mut() {
        match s {
            StructuredStmt::ContinueLabel(l) if *l == label => {
                *s = StructuredStmt::Continue;
            }
            StructuredStmt::BreakLabel(l) if *l == label && !in_switch => {
                *s = StructuredStmt::Break;
            }
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                demote_depth0_label_jumps(then_body, label, in_switch);
                demote_depth0_label_jumps(else_body, label, in_switch);
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases.iter_mut() {
                    demote_depth0_label_jumps(b, label, true);
                }
                demote_depth0_label_jumps(default, label, true);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                demote_depth0_label_jumps(try_body, label, in_switch);
                for c in catches.iter_mut() {
                    demote_depth0_label_jumps(&mut c.body, label, in_switch);
                }
            }
            // Do not recurse into inner loops (their `continue`/`break` target themselves)
            _ => {}
        }
    }
}

fn contains_label_jump(stmts: &[StructuredStmt], target_label: u32) -> bool {
    for s in stmts {
        match s {
            StructuredStmt::BreakLabel(l) | StructuredStmt::ContinueLabel(l)
                if *l == target_label =>
            {
                return true;
            }
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if contains_label_jump(then_body, target_label)
                    || contains_label_jump(else_body, target_label)
                {
                    return true;
                }
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                if contains_label_jump(body, target_label) {
                    return true;
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                if contains_label_jump(std::slice::from_ref(body.as_ref()), target_label) {
                    return true;
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                if cases
                    .iter()
                    .any(|(_, b)| contains_label_jump(b, target_label))
                    || contains_label_jump(default, target_label)
                {
                    return true;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if contains_label_jump(try_body, target_label)
                    || catches
                        .iter()
                        .any(|c| contains_label_jump(&c.body, target_label))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn contains_continue_label(stmts: &[StructuredStmt], target_label: u32) -> bool {
    for s in stmts {
        match s {
            StructuredStmt::ContinueLabel(l) if *l == target_label => return true,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if contains_continue_label(then_body, target_label)
                    || contains_continue_label(else_body, target_label)
                {
                    return true;
                }
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                if contains_continue_label(body, target_label) {
                    return true;
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                if contains_continue_label(std::slice::from_ref(body.as_ref()), target_label) {
                    return true;
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                if cases
                    .iter()
                    .any(|(_, b)| contains_continue_label(b, target_label))
                    || contains_continue_label(default, target_label)
                {
                    return true;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if contains_continue_label(try_body, target_label)
                    || catches
                        .iter()
                        .any(|c| contains_continue_label(&c.body, target_label))
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Returns true iff every `ContinueLabel(target_label)` inside `stmts` is immediately preceded by
/// `StructuredStmt::Ir(step_stmt)` in the same statement list.
fn all_continue_labels_preceded_by(
    stmts: &[StructuredStmt],
    target_label: u32,
    step_stmt: &IrStmt,
) -> bool {
    for (idx, s) in stmts.iter().enumerate() {
        match s {
            StructuredStmt::ContinueLabel(l) if *l == target_label => {
                if idx == 0 {
                    return false;
                }
                if !matches!(&stmts[idx - 1], StructuredStmt::Ir(prev) if prev == step_stmt) {
                    return false;
                }
            }
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if !all_continue_labels_preceded_by(then_body, target_label, step_stmt)
                    || !all_continue_labels_preceded_by(else_body, target_label, step_stmt)
                {
                    return false;
                }
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                if !all_continue_labels_preceded_by(body, target_label, step_stmt) {
                    return false;
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                if !all_continue_labels_preceded_by(
                    std::slice::from_ref(body.as_ref()),
                    target_label,
                    step_stmt,
                ) {
                    return false;
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                if !cases
                    .iter()
                    .all(|(_, b)| all_continue_labels_preceded_by(b, target_label, step_stmt))
                    || !all_continue_labels_preceded_by(default, target_label, step_stmt)
                {
                    return false;
                }
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                if !all_continue_labels_preceded_by(try_body, target_label, step_stmt)
                    || !catches
                        .iter()
                        .all(|c| all_continue_labels_preceded_by(&c.body, target_label, step_stmt))
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

fn strip_step_before_continue_label(
    stmts: &mut Vec<StructuredStmt>,
    target_label: u32,
    step_stmt: &IrStmt,
) {
    let mut out = Vec::with_capacity(stmts.len());
    let mut iter = stmts.drain(..).peekable();
    while let Some(mut s) = iter.next() {
        if let StructuredStmt::Ir(ref ir_s) = s
            && ir_s == step_stmt
            && matches!(iter.peek(), Some(StructuredStmt::ContinueLabel(l)) if *l == target_label)
        {
            continue;
        }
        match &mut s {
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                strip_step_before_continue_label(then_body, target_label, step_stmt);
                strip_step_before_continue_label(else_body, target_label, step_stmt);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => {
                strip_step_before_continue_label(body, target_label, step_stmt);
            }
            StructuredStmt::Labeled { body, .. } => {
                let mut tmp = vec![*body.clone()];
                strip_step_before_continue_label(&mut tmp, target_label, step_stmt);
                if let Some(only) = tmp.into_iter().next() {
                    *body = Box::new(only);
                }
            }
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases.iter_mut() {
                    strip_step_before_continue_label(b, target_label, step_stmt);
                }
                strip_step_before_continue_label(default, target_label, step_stmt);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                strip_step_before_continue_label(try_body, target_label, step_stmt);
                for c in catches.iter_mut() {
                    strip_step_before_continue_label(&mut c.body, target_label, step_stmt);
                }
            }
            _ => {}
        }
        out.push(s);
    }
    drop(iter);
    *stmts = out;
}

fn always_terminates(body: &[StructuredStmt]) -> bool {
    matches!(
        body.last(),
        Some(
            StructuredStmt::Return(_)
                | StructuredStmt::ReturnBool(_)
                | StructuredStmt::Throw(_)
                | StructuredStmt::Break
                | StructuredStmt::BreakLabel(_)
                | StructuredStmt::Continue
                | StructuredStmt::ContinueLabel(_)
        )
    )
}

/// True when the last statement proves that control cannot fall off the end of this body.
fn definitely_exits_or_continues(body: &[StructuredStmt]) -> bool {
    body.last().is_some_and(stmt_definitely_exits)
}

fn stmt_definitely_exits(stmt: &StructuredStmt) -> bool {
    match stmt {
        StructuredStmt::Return(_)
        | StructuredStmt::ReturnBool(_)
        | StructuredStmt::Throw(_)
        | StructuredStmt::Break
        | StructuredStmt::BreakLabel(_)
        | StructuredStmt::Continue
        | StructuredStmt::ContinueLabel(_) => true,
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => definitely_exits_or_continues(then_body) && definitely_exits_or_continues(else_body),
        StructuredStmt::TryCatch { try_body, catches } => {
            definitely_exits_or_continues(try_body)
                && catches
                    .iter()
                    .all(|c| definitely_exits_or_continues(&c.body))
        }
        _ => false,
    }
}

fn compute_terminal_only_blocks(
    rpo: &[u32],
    succs: &HashMap<u32, Vec<u32>>,
    block_map: &HashMap<u32, &IrBlock>,
) -> HashSet<u32> {
    let mut term_only = HashSet::new();
    for &u in rpo {
        if is_terminal_only_subgraph(u, succs, block_map) {
            term_only.insert(u);
        }
    }
    term_only
}

fn is_terminal_only_subgraph(
    start: u32,
    succs: &HashMap<u32, Vec<u32>>,
    block_map: &HashMap<u32, &IrBlock>,
) -> bool {
    let mut visited = HashSet::new();
    let mut stack = vec![start];
    while let Some(u) = stack.pop() {
        if !visited.insert(u) {
            // Contains a cycle -> not a pure terminal tail
            return false;
        }
        if visited.len() > 8 {
            return false;
        }
        let Some(b) = block_map.get(&u) else {
            return false;
        };
        if !b.exception_edges.is_empty() && !block_cannot_throw(b) {
            return false;
        }
        match &b.terminator {
            IrTerminator::Return(_) | IrTerminator::Throw(_) | IrTerminator::Unreachable => {}
            _ => {
                if let Some(s_list) = succs.get(&u) {
                    for &v in s_list {
                        stack.push(v);
                    }
                }
            }
        }
    }
    !visited.is_empty()
}

/// A block whose statements and exit cannot throw (variable copies, releasing a monitor held in a
/// variable, returning a variable or constant): its exception edges can never be taken.
fn block_cannot_throw(b: &IrBlock) -> bool {
    fn atom(e: &IrExpr) -> bool {
        matches!(
            e,
            IrExpr::Local(..)
                | IrExpr::Temp(..)
                | IrExpr::StackReg(..)
                | IrExpr::This(_)
                | IrExpr::Null
                | IrExpr::IntConst(_)
                | IrExpr::LongConst(_)
                | IrExpr::FloatConst(_)
                | IrExpr::DoubleConst(_)
                | IrExpr::StringConst(_)
        )
    }
    let stmts_ok = b.stmts.iter().all(|s| match s {
        IrStmt::MonitorExit(e) | IrStmt::Expr(e) => atom(e),
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. } => atom(value),
        _ => false,
    });
    stmts_ok
        && match &b.terminator {
            IrTerminator::Return(None) | IrTerminator::Goto(_) => true,
            IrTerminator::Return(Some(e)) => atom(e),
            _ => false,
        }
}

fn compute_rpo(entry: u32, succs: &HashMap<u32, Vec<u32>>) -> Vec<u32> {
    let mut visited = HashSet::new();
    let mut postorder = Vec::new();
    // Iterative DFS using explicit stack of (node, next_child_idx)
    let mut stack: Vec<(u32, usize)> = vec![(entry, 0)];
    visited.insert(entry);
    while let Some((u, idx)) = stack.last_mut() {
        let node = *u;
        let children = succs.get(&node);
        let len = children.map_or(0, Vec::len);
        if *idx < len {
            let v = children.unwrap()[*idx];
            *idx += 1;
            if visited.insert(v) {
                stack.push((v, 0));
            }
        } else {
            stack.pop();
            postorder.push(node);
        }
    }
    postorder.reverse();
    postorder
}

fn compute_dominators(
    entry: u32,
    rpo: &[u32],
    preds: &HashMap<u32, Vec<u32>>,
    rpo_set: &HashSet<u32>,
) -> HashMap<u32, u32> {
    let rpo_num: HashMap<u32, usize> = rpo.iter().enumerate().map(|(i, &b)| (b, i)).collect();
    let mut doms: HashMap<u32, u32> = HashMap::new();
    doms.insert(entry, entry);

    let intersect = |mut b1: u32, mut b2: u32, doms: &HashMap<u32, u32>| -> u32 {
        while b1 != b2 {
            while rpo_num[&b1] > rpo_num[&b2] {
                b1 = doms[&b1];
            }
            while rpo_num[&b2] > rpo_num[&b1] {
                b2 = doms[&b2];
            }
        }
        b1
    };

    let mut changed = true;
    while changed {
        changed = false;
        for &b in rpo.iter().skip(1) {
            let Some(ps) = preds.get(&b) else {
                continue;
            };
            let mut new_idom: Option<u32> = None;
            for &p in ps {
                if !rpo_set.contains(&p) || !doms.contains_key(&p) {
                    continue;
                }
                new_idom = Some(match new_idom {
                    None => p,
                    Some(cur) => intersect(p, cur, &doms),
                });
            }
            if let Some(idom) = new_idom
                && doms.get(&b).copied() != Some(idom)
            {
                doms.insert(b, idom);
                changed = true;
            }
        }
    }

    doms
}

fn dominates(doms: &HashMap<u32, u32>, a: u32, mut b: u32) -> bool {
    loop {
        if a == b {
            return true;
        }
        let Some(&next) = doms.get(&b) else {
            return false;
        };
        if next == b {
            return false;
        }
        b = next;
    }
}

fn has_non_backedge_cycle(
    rpo: &[u32],
    succs: &HashMap<u32, Vec<u32>>,
    doms: &HashMap<u32, u32>,
) -> bool {
    let mut state: HashMap<u32, u8> = HashMap::new();
    for &start in rpo {
        if state.get(&start).copied().unwrap_or(0) != 0 {
            continue;
        }
        let mut stack: Vec<(u32, usize)> = vec![(start, 0)];
        state.insert(start, 1);
        while let Some((u, idx)) = stack.last_mut() {
            let node = *u;
            let children = succs.get(&node);
            let len = children.map_or(0, Vec::len);
            if *idx < len {
                let v = children.unwrap()[*idx];
                *idx += 1;
                if dominates(doms, v, node) {
                    continue;
                }
                match state.get(&v).copied().unwrap_or(0) {
                    1 => return true,
                    0 => {
                        state.insert(v, 1);
                        stack.push((v, 0));
                    }
                    _ => {}
                }
            } else {
                state.insert(node, 2);
                stack.pop();
            }
        }
    }
    false
}

fn compute_post_dominators(
    rpo: &[u32],
    succs: &HashMap<u32, Vec<u32>>,
) -> HashMap<u32, Option<u32>> {
    const EXIT: u32 = u32::MAX;
    let rpo_set: HashSet<u32> = rpo.iter().copied().collect();

    let mut rev_succs: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut rev_preds: HashMap<u32, Vec<u32>> = HashMap::new();
    for &u in rpo {
        let s = succs.get(&u).cloned().unwrap_or_default();
        let filtered: Vec<u32> = s.into_iter().filter(|v| rpo_set.contains(v)).collect();
        if filtered.is_empty() {
            rev_succs.entry(EXIT).or_default().push(u);
            rev_preds.entry(u).or_default().push(EXIT);
        } else {
            for v in filtered {
                rev_succs.entry(v).or_default().push(u);
                rev_preds.entry(u).or_default().push(v);
            }
        }
    }

    let rev_rpo = compute_rpo(EXIT, &rev_succs);
    let rev_rpo_set: HashSet<u32> = rev_rpo.iter().copied().collect();
    let pdoms = compute_dominators(EXIT, &rev_rpo, &rev_preds, &rev_rpo_set);

    let mut out = HashMap::new();
    for &u in rpo {
        let pd = pdoms.get(&u).copied().filter(|&p| p != EXIT && p != u);
        out.insert(u, pd);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_ir::{CmpOp, IrType, LocalVar, StackReg, TypeBucket};

    fn dummy_cond() -> IrCondition {
        IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: IrExpr::Local(
                LocalVar {
                    slot: 0,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            ),
            rhs: IrExpr::IntConst(0),
        }
    }

    fn mk_block(
        id: u32,
        terminator: IrTerminator,
        exception_edges: Vec<BlockExceptionEdge>,
    ) -> IrBlock {
        IrBlock {
            id,
            start_pc: id,
            stmts: Vec::new(),
            terminator,
            exception_edges,
            is_handler_entry: false,
            handler_catch_type: None,
        }
    }

    #[test]
    fn exiting_arms_inside_an_else_continue_its_else_if_chain() {
        let opcode = |k| IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: IrExpr::Local(
                LocalVar {
                    slot: 1,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            ),
            rhs: IrExpr::IntConst(k),
        };
        let work = |k| StructuredStmt::Ir(IrStmt::Expr(IrExpr::IntConst(k)));
        let arm = |k, body: Vec<StructuredStmt>, else_body| StructuredStmt::If {
            cond: opcode(k),
            then_body: body,
            else_body,
        };
        let ret = || StructuredStmt::Return(None);
        // 742's ObjType.decode: `else { if (op == 40) { ...; return; } if (op == 41) ... }`.
        let split = || {
            arm(
                1,
                vec![work(1)],
                vec![
                    arm(40, vec![work(40), ret()], vec![]),
                    arm(41, vec![work(41), ret()], vec![]),
                    work(99),
                ],
            )
        };
        let mut tail = vec![split()];
        fold_else_exit_chains(&mut tail, true);
        let chain = |exit: bool| {
            let body = |k| {
                let mut b = vec![work(k)];
                if exit {
                    b.push(ret());
                }
                b
            };
            arm(
                1,
                vec![work(1)],
                vec![arm(40, body(40), vec![arm(41, body(41), vec![work(99)])])],
            )
        };
        assert_eq!(tail, vec![chain(false)]);

        // The method's own final `return;` follows the chain until the emitter drops it.
        let mut before_return = vec![split(), ret()];
        fold_else_exit_chains(&mut before_return, true);
        assert_eq!(before_return, vec![chain(false), ret()]);

        // Mid-method the arms keep their exits.
        let mut middle = vec![split(), work(7)];
        fold_else_exit_chains(&mut middle, true);
        assert_eq!(middle, vec![chain(true), work(7)]);

        // An arm whose rest only repeats its exit is left for the shared-tail merge.
        let shared = vec![arm(
            1,
            vec![work(1)],
            vec![
                arm(2, vec![work(2), StructuredStmt::Break], vec![]),
                StructuredStmt::Break,
            ],
        )];
        let mut kept = shared.clone();
        fold_else_exit_chains(&mut kept, false);
        assert_eq!(kept, shared);

        // A guard clause at the top of a body stays flat.
        let guard = vec![arm(1, vec![work(1), ret()], vec![]), work(2)];
        let mut flat = guard.clone();
        fold_else_exit_chains(&mut flat, true);
        assert_eq!(flat, guard);
    }

    #[test]
    fn guards_before_a_last_if_join_its_else_if_chain() {
        let encoding = |k| IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: IrExpr::Local(
                LocalVar {
                    slot: 1,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            ),
            rhs: IrExpr::IntConst(k),
        };
        let work = |k| StructuredStmt::Ir(IrStmt::Expr(IrExpr::IntConst(k)));
        let arm = |k, then_body, else_body| StructuredStmt::If {
            cond: encoding(k),
            then_body,
            else_body,
        };
        let ret = || StructuredStmt::Return(None);
        let guard = |k| arm(k, vec![work(k), ret()], vec![]);
        let chained = |s: Vec<StructuredStmt>| {
            let mut s = s;
            chain_guards_at_the_end(&mut s, false);
            s
        };

        // 225's Pix32: `if (encoding == 0) { ...; return; } if (encoding == 1) { ... }`, before
        // the method's own final `return;`. A run of guards folds into one chain.
        assert_eq!(
            chained(vec![
                guard(0),
                guard(1),
                arm(2, vec![work(2)], vec![]),
                ret()
            ]),
            vec![
                arm(
                    0,
                    vec![work(0), ret()],
                    vec![arm(
                        1,
                        vec![work(1), ret()],
                        vec![arm(2, vec![work(2)], vec![])]
                    )]
                ),
                ret()
            ]
        );

        // The same at the end of a catch and of an `if` arm that ends the method.
        let catch = |body| StructuredStmt::TryCatch {
            try_body: vec![work(9)],
            catches: vec![StructuredCatch {
                catch_type: None,
                body,
            }],
        };
        let joined = arm(0, vec![work(0), ret()], vec![arm(1, vec![work(1)], vec![])]);
        assert_eq!(
            chained(vec![catch(vec![guard(0), arm(1, vec![work(1)], vec![])])]),
            vec![catch(vec![joined.clone()])]
        );
        assert_eq!(
            chained(vec![arm(
                5,
                vec![guard(0), arm(1, vec![work(1)], vec![])],
                vec![]
            )]),
            vec![arm(5, vec![joined], vec![])]
        );

        // Left as they are: a guard before other statements, a guard before an `if` with more
        // after it, a guard that only returns, and anything in a `finally`.
        for kept in [
            vec![guard(0), work(1)],
            vec![guard(0), arm(1, vec![work(1)], vec![]), work(2)],
            vec![arm(0, vec![ret()], vec![]), arm(1, vec![work(1)], vec![])],
            vec![StructuredStmt::TryCatch {
                try_body: vec![work(9)],
                catches: vec![StructuredCatch {
                    catch_type: Some(FINALLY_CATCH.into()),
                    body: vec![guard(0), arm(1, vec![work(1)], vec![])],
                }],
            }],
        ] {
            assert_eq!(chained(kept.clone()), kept);
        }
    }

    #[test]
    fn bare_return_guards_at_the_end_become_the_ifs_they_skipped() {
        let local = |slot| {
            IrExpr::Local(
                LocalVar {
                    slot,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            )
        };
        let cmp = |op, slot, k| IrCondition::IntCmp {
            op,
            lhs: local(slot),
            rhs: IrExpr::IntConst(k),
        };
        let work = |k| StructuredStmt::Ir(IrStmt::Expr(IrExpr::IntConst(k)));
        let iff = |cond, then_body, else_body| StructuredStmt::If {
            cond,
            then_body,
            else_body,
        };
        let ret = || StructuredStmt::Return(None);
        let bare = |cond| iff(cond, vec![ret()], vec![]);
        let chained = |s: Vec<StructuredStmt>| {
            let mut s = s;
            chain_guards_at_the_end(&mut s, false);
            s
        };

        // 647's ObjType.decode: `if (op == 7) { x = ...; if (x <= 32767) { return; } x -= 65536;
        // return; } ... if (op != 249) { return; } params...`, the guards of an `else if` chain.
        let arm7 = |inner: Vec<StructuredStmt>| iff(cmp(CmpOp::Eq, 1, 7), inner, vec![]);
        assert_eq!(
            chained(vec![
                arm7(vec![
                    work(1),
                    bare(cmp(CmpOp::Le, 2, 32767)),
                    work(2),
                    ret()
                ]),
                bare(cmp(CmpOp::Ne, 1, 249)),
                work(3),
                work(4),
                ret(),
            ]),
            vec![
                iff(
                    cmp(CmpOp::Eq, 1, 7),
                    vec![
                        work(1),
                        iff(cmp(CmpOp::Gt, 2, 32767), vec![work(2)], vec![]),
                        ret()
                    ],
                    vec![iff(cmp(CmpOp::Eq, 1, 249), vec![work(3), work(4)], vec![])]
                ),
                ret(),
            ]
        );

        // 647's if_player ops: separate `if (op == 9) { ... }`s, the last one's jump made a
        // `return;`. It comes back as its own `if`; the others stay separate.
        assert_eq!(
            chained(vec![
                iff(cmp(CmpOp::Eq, 1, 9), vec![work(9)], vec![]),
                bare(cmp(CmpOp::Ne, 1, 10)),
                work(10),
            ]),
            vec![
                iff(cmp(CmpOp::Eq, 1, 9), vec![work(9)], vec![]),
                iff(cmp(CmpOp::Eq, 1, 10), vec![work(10)], vec![]),
            ]
        );

        // In an arm every bare guard goes, the later ones inside the earlier.
        assert_eq!(
            chained(vec![iff(
                cmp(CmpOp::Eq, 1, 0),
                vec![work(0)],
                vec![
                    work(1),
                    bare(cmp(CmpOp::Eq, 2, 0)),
                    work(2),
                    bare(cmp(CmpOp::Eq, 3, 0)),
                    work(3),
                ]
            )]),
            vec![iff(
                cmp(CmpOp::Eq, 1, 0),
                vec![work(0)],
                vec![
                    work(1),
                    iff(
                        cmp(CmpOp::Ne, 2, 0),
                        vec![work(2), iff(cmp(CmpOp::Ne, 3, 0), vec![work(3)], vec![])],
                        vec![]
                    ),
                ]
            )]
        );

        // 647's attachLocAnim: `else if (layer == 3) { if (o == null) { return; }
        // if (!(o instanceof Animated)) { change(); return; } animate(); }`.
        assert_eq!(
            chained(vec![iff(
                cmp(CmpOp::Eq, 1, 2),
                vec![work(2)],
                vec![iff(
                    cmp(CmpOp::Eq, 1, 3),
                    vec![
                        bare(cmp(CmpOp::Eq, 2, 0)),
                        iff(cmp(CmpOp::Eq, 3, 0), vec![work(3), ret()], vec![]),
                        work(4),
                    ],
                    vec![]
                )]
            )]),
            vec![iff(
                cmp(CmpOp::Eq, 1, 2),
                vec![work(2)],
                vec![iff(
                    cmp(CmpOp::Eq, 1, 3),
                    vec![iff(
                        cmp(CmpOp::Ne, 2, 0),
                        vec![iff(
                            cmp(CmpOp::Eq, 3, 0),
                            vec![work(3), ret()],
                            vec![work(4)]
                        )],
                        vec![]
                    )],
                    vec![]
                )]
            )]
        );

        // 647's SeqType: `else if (op == 19) { if (volumes == null) { init; put; return; } put; }`
        // keeps one `put`.
        assert_eq!(
            chained(vec![iff(
                cmp(CmpOp::Eq, 1, 18),
                vec![work(18)],
                vec![iff(
                    cmp(CmpOp::Eq, 1, 19),
                    vec![
                        iff(cmp(CmpOp::Eq, 2, 0), vec![work(1), work(2), ret()], vec![]),
                        work(2),
                    ],
                    vec![]
                )]
            )]),
            vec![iff(
                cmp(CmpOp::Eq, 1, 18),
                vec![work(18)],
                vec![iff(
                    cmp(CmpOp::Eq, 1, 19),
                    vec![iff(cmp(CmpOp::Eq, 2, 0), vec![work(1)], vec![]), work(2)],
                    vec![]
                )]
            )]
        );

        // Left as they are: a guard clause in the method body, one after an `if` on another
        // value, and one inside a lone `if` (not an arm).
        for kept in [
            vec![work(0), bare(cmp(CmpOp::Eq, 1, 0)), work(1)],
            vec![
                iff(cmp(CmpOp::Eq, 2, 9), vec![work(9)], vec![]),
                bare(cmp(CmpOp::Ne, 1, 10)),
                work(10),
            ],
            vec![iff(
                cmp(CmpOp::Eq, 1, 0),
                vec![work(1), bare(cmp(CmpOp::Eq, 2, 0)), work(2)],
                vec![],
            )],
            vec![iff(
                cmp(CmpOp::Eq, 1, 0),
                vec![
                    work(1),
                    iff(cmp(CmpOp::Eq, 2, 0), vec![work(2), ret()], vec![]),
                    work(3),
                ],
                vec![],
            )],
        ] {
            assert_eq!(chained(kept.clone()), kept);
        }
    }

    #[test]
    fn retry_loops_inside_outer_try_structure_cleanly() {
        let ex_outer = BlockExceptionEdge {
            catch_type: Some("java/lang/Throwable".into()),
            handler_block: 27,
        };
        let ex_10 = BlockExceptionEdge {
            catch_type: Some("java/lang/Exception".into()),
            handler_block: 10,
        };
        let ex_21 = BlockExceptionEdge {
            catch_type: Some("java/lang/Exception".into()),
            handler_block: 21,
        };
        let ret_s0 = IrTerminator::Return(Some(IrExpr::StackReg(
            StackReg {
                slot: 0,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        )));

        let blocks = vec![
            mk_block(
                0,
                IrTerminator::CondBranch {
                    cond: dummy_cond(),
                    true_target: 3,
                    false_target: 1,
                },
                vec![ex_outer.clone()],
            ),
            mk_block(1, IrTerminator::Goto(2), vec![ex_outer.clone()]),
            mk_block(2, ret_s0.clone(), vec![]),
            mk_block(
                3,
                IrTerminator::CondBranch {
                    cond: dummy_cond(),
                    true_target: 5,
                    false_target: 4,
                },
                vec![ex_outer.clone()],
            ),
            mk_block(4, IrTerminator::Goto(5), vec![ex_outer.clone()]),
            mk_block(5, IrTerminator::Goto(6), vec![ex_outer.clone()]),
            mk_block(6, IrTerminator::Goto(7), vec![ex_outer.clone()]),
            mk_block(
                7,
                IrTerminator::CondBranch {
                    cond: dummy_cond(),
                    true_target: 11,
                    false_target: 15,
                },
                vec![ex_10, ex_outer.clone()],
            ),
            mk_block(10, IrTerminator::Goto(11), vec![ex_outer.clone()]),
            mk_block(
                11,
                IrTerminator::CondBranch {
                    cond: dummy_cond(),
                    true_target: 14,
                    false_target: 12,
                },
                vec![ex_outer.clone()],
            ),
            mk_block(12, IrTerminator::Goto(13), vec![ex_outer.clone()]),
            mk_block(13, ret_s0.clone(), vec![]),
            mk_block(14, IrTerminator::Goto(6), vec![ex_outer.clone()]),
            mk_block(
                15,
                IrTerminator::CondBranch {
                    cond: dummy_cond(),
                    true_target: 18,
                    false_target: 16,
                },
                vec![ex_outer.clone()],
            ),
            mk_block(16, IrTerminator::Goto(17), vec![ex_outer.clone()]),
            mk_block(17, ret_s0.clone(), vec![]),
            mk_block(18, IrTerminator::Goto(19), vec![ex_outer.clone()]),
            mk_block(19, IrTerminator::Goto(25), vec![ex_21, ex_outer.clone()]),
            mk_block(
                21,
                IrTerminator::CondBranch {
                    cond: dummy_cond(),
                    true_target: 24,
                    false_target: 22,
                },
                vec![ex_outer.clone()],
            ),
            mk_block(22, IrTerminator::Goto(23), vec![ex_outer.clone()]),
            mk_block(23, ret_s0.clone(), vec![]),
            mk_block(24, IrTerminator::Goto(19), vec![ex_outer.clone()]),
            mk_block(25, IrTerminator::Goto(26), vec![ex_outer.clone()]),
            mk_block(26, ret_s0.clone(), vec![]),
            mk_block(27, IrTerminator::Return(Some(IrExpr::IntConst(-5))), vec![]),
        ];

        let method = IrMethod {
            class_name: "Test".into(),
            method_name: "init".into(),
            descriptor: "()I".into(),
            is_static: true,
            params: vec![],
            return_type: lazarus_classfile::ReturnType::Type(lazarus_classfile::FieldType::Base(
                lazarus_classfile::BaseType::Int,
            )),
            blocks,
            locals: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
        };

        let structured = try_structure_reducible(&method, None, None);
        assert!(
            structured.is_some(),
            "expected retry loops inside outer try to structure without dispatch fallback"
        );
    }

    fn work(slot: u16) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::AssignLocal {
            dst: LocalVar {
                slot,
                bucket: TypeBucket::Int,
            },
            value: IrExpr::IntConst(1),
        })
    }

    fn if_then(then_body: Vec<StructuredStmt>) -> StructuredStmt {
        StructuredStmt::If {
            cond: dummy_cond(),
            then_body,
            else_body: vec![],
        }
    }

    #[test]
    fn drops_unreachable_return_after_exiting_try_and_catch() {
        let handler = StructuredStmt::If {
            cond: dummy_cond(),
            then_body: vec![StructuredStmt::ReturnBool(dummy_cond())],
            else_body: vec![StructuredStmt::Throw(IrExpr::Null)],
        };
        let mut stmts = vec![
            StructuredStmt::TryCatch {
                try_body: vec![StructuredStmt::Throw(IrExpr::Null)],
                catches: vec![StructuredCatch {
                    catch_type: None,
                    body: vec![handler.clone(), work(1)],
                }],
            },
            StructuredStmt::Return(Some(IrExpr::StackReg(
                StackReg {
                    slot: 0,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            ))),
        ];
        drop_unreachable_tails(&mut stmts);
        assert_eq!(
            stmts,
            vec![StructuredStmt::TryCatch {
                try_body: vec![StructuredStmt::Throw(IrExpr::Null)],
                catches: vec![StructuredCatch {
                    catch_type: None,
                    body: vec![handler],
                }],
            }]
        );
    }

    #[test]
    fn keeps_reachable_tails_after_branches_handlers_and_loops() {
        let ret = StructuredStmt::Return(None);
        for stmt in [
            if_then(vec![ret.clone()]),
            StructuredStmt::TryCatch {
                try_body: vec![work(1)],
                catches: vec![StructuredCatch {
                    catch_type: None,
                    body: vec![ret.clone()],
                }],
            },
            StructuredStmt::TryCatch {
                try_body: vec![StructuredStmt::Throw(IrExpr::Null)],
                catches: vec![
                    StructuredCatch {
                        catch_type: Some("java/io/IOException".into()),
                        body: vec![ret.clone()],
                    },
                    StructuredCatch {
                        catch_type: None,
                        body: vec![],
                    },
                ],
            },
            StructuredStmt::Loop {
                body: vec![StructuredStmt::Break],
            },
        ] {
            let expected = vec![stmt, work(2), ret.clone()];
            let mut stmts = expected.clone();
            drop_unreachable_tails(&mut stmts);
            assert_eq!(stmts, expected);
        }
    }

    fn polished(s: StructuredStmt) -> Vec<StructuredStmt> {
        let mut v = vec![s];
        polish_pass(&mut v);
        v
    }

    fn has_do_while(stmts: &[StructuredStmt]) -> bool {
        stmts.iter().any(|s| match s {
            StructuredStmt::DoWhile { .. } => true,
            StructuredStmt::Labeled { body, .. } => has_do_while(std::slice::from_ref(body)),
            _ => false,
        })
    }

    #[test]
    fn a_loop_ending_in_a_break_test_becomes_do_while_only_if_nothing_continues_it() {
        // while (true) { a = 1; if (c) break; }  ->  do { a = 1; } while (!c)
        let plain = StructuredStmt::Loop {
            body: vec![work(1), if_then(vec![StructuredStmt::Break])],
        };
        assert!(has_do_while(&polished(plain)));

        // while (true) { if (c) { b = 1; continue; } a = 1; if (c) break; }: the `continue` goes
        // back to the top, where a `do ... while` would test the condition first
        let continued = StructuredStmt::Loop {
            body: vec![
                if_then(vec![work(2), StructuredStmt::Continue]),
                work(1),
                if_then(vec![StructuredStmt::Break]),
            ],
        };
        assert!(!has_do_while(&polished(continued)));

        // L: while (true) { while (c) { if (c) continue L; b = 1; } a = 1; if (c) break; }
        let labeled = StructuredStmt::Labeled {
            label: 7,
            body: Box::new(StructuredStmt::Loop {
                body: vec![
                    StructuredStmt::While {
                        cond: dummy_cond(),
                        body: vec![if_then(vec![StructuredStmt::ContinueLabel(7)]), work(2)],
                    },
                    work(1),
                    if_then(vec![StructuredStmt::Break]),
                ],
            }),
        };
        assert!(!has_do_while(&polished(labeled)));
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

    fn set(slot: u16, value: IrExpr) -> IrStmt {
        IrStmt::AssignLocal {
            dst: LocalVar {
                slot,
                bucket: TypeBucket::Int,
            },
            value,
        }
    }

    fn bump(slot: u16) -> IrStmt {
        set(
            slot,
            IrExpr::BinOp {
                op: lazarus_ir::BinOp::IAdd,
                lhs: Box::new(local(slot)),
                rhs: Box::new(IrExpr::IntConst(1)),
                ty: IrType::Int,
            },
        )
    }

    /// `slot < 10`, branching to `body` or `out`
    fn test_below_10(id: u32, slot: u16, body: u32, out: u32) -> IrBlock {
        mk_block(
            id,
            IrTerminator::CondBranch {
                cond: IrCondition::IntCmp {
                    op: CmpOp::Lt,
                    lhs: local(slot),
                    rhs: IrExpr::IntConst(10),
                },
                true_target: body,
                false_target: out,
            },
            vec![],
        )
    }

    fn block(id: u32, stmts: Vec<IrStmt>, terminator: IrTerminator) -> IrBlock {
        IrBlock {
            stmts,
            ..mk_block(id, terminator, vec![])
        }
    }

    fn structured(blocks: Vec<IrBlock>) -> Vec<StructuredStmt> {
        structure_method(&IrMethod {
            class_name: "Test".into(),
            method_name: "loops".into(),
            descriptor: "()V".into(),
            is_static: true,
            params: vec![],
            return_type: lazarus_classfile::ReturnType::Void,
            blocks,
            locals: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
        })
    }

    #[test]
    fn switch_back_to_itself_evaluates_the_selector_on_each_iteration() {
        let selector = IrExpr::PostIncLocal {
            var: LocalVar {
                slot: 0,
                bucket: TypeBucket::Int,
            },
            delta: 1,
        };
        let body = structured(vec![mk_block(
            0,
            IrTerminator::Switch {
                expr: selector.clone(),
                cases: vec![],
                default_target: 0,
            },
            vec![],
        )]);
        assert_eq!(
            body,
            [StructuredStmt::Loop {
                body: vec![StructuredStmt::Ir(IrStmt::Expr(selector))],
            }]
        );
    }

    #[test]
    fn switch_in_try_leaves_its_loop_before_running_separately_protected_exits() {
        let reference = |slot, ty| {
            IrExpr::Local(
                LocalVar {
                    slot,
                    bucket: TypeBucket::Ref,
                },
                ty,
            )
        };
        let exception = |slot| reference(slot, IrType::Ref("java/lang/Throwable".into()));
        let handler = |name: &str, handler_block| BlockExceptionEdge {
            catch_type: Some(name.into()),
            handler_block,
        };
        let blocks = vec![
            mk_block(
                0,
                IrTerminator::Switch {
                    expr: IrExpr::ArrayLength(Box::new(reference(
                        0,
                        IrType::Array(Box::new(lazarus_ir::ArrayElemType::Int)),
                    ))),
                    // Exercise a switch inside the protected loop, with two shared exits.
                    cases: vec![(10, 1), (11, 1), (20, 2), (21, 2)],
                    default_target: 0,
                },
                vec![handler("java/lang/NullPointerException", 3)],
            ),
            mk_block(
                1,
                IrTerminator::Throw(exception(1)),
                vec![handler("FirstCleanup", 4)],
            ),
            mk_block(
                2,
                IrTerminator::Throw(exception(2)),
                vec![handler("SecondCleanup", 5)],
            ),
            mk_block(3, IrTerminator::Goto(2), vec![]),
            mk_block(4, IrTerminator::Return(None), vec![]),
            mk_block(5, IrTerminator::Return(None), vec![]),
        ];
        let result = structured(blocks);
        let [
            StructuredStmt::Labeled { label, body },
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            },
            rest @ ..,
        ] = &result[..]
        else {
            panic!("expected a protected region followed by its two exits: {result:?}");
        };
        let StructuredStmt::TryCatch { try_body, catches } = body.as_ref() else {
            panic!()
        };
        let [StructuredStmt::Loop { body }] = &try_body[..] else {
            panic!()
        };
        let [StructuredStmt::Switch { cases, default, .. }] = &body[..] else {
            panic!()
        };
        let IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: IrExpr::Temp(selector, _),
            rhs: IrExpr::IntConst(first),
        } = cond
        else {
            panic!()
        };
        let route = |arm: &[StructuredStmt]| {
            let [
                StructuredStmt::Ir(IrStmt::AssignTemp {
                    id,
                    value: IrExpr::IntConst(value),
                    ..
                }),
                StructuredStmt::BreakLabel(dest),
            ] = arm
            else {
                panic!("invalid exit {arm:?}")
            };
            assert_eq!((dest, id), (label, selector));
            *value
        };
        assert_eq!(default, &[StructuredStmt::Continue]);
        assert_eq!(cases[0].0, [10, 11]);
        assert_eq!(cases[1].0, [20, 21]);
        assert_eq!(route(&cases[0].1), *first);
        assert_ne!(route(&cases[1].1), *first);
        assert_eq!(
            catches[0].catch_type.as_deref(),
            Some("java/lang/NullPointerException")
        );
        assert_eq!(route(&catches[0].body), route(&cases[1].1));
        for (arm, slot, name) in [
            (then_body.as_slice(), 1, "FirstCleanup"),
            (
                if else_body.is_empty() {
                    rest
                } else {
                    else_body
                },
                2,
                "SecondCleanup",
            ),
        ] {
            let [StructuredStmt::TryCatch { try_body, catches }] = &arm[..] else {
                panic!("{arm:?}")
            };
            assert_eq!(try_body, &[StructuredStmt::Throw(exception(slot))]);
            assert_eq!(catches[0].catch_type.as_deref(), Some(name));
        }
    }

    #[test]
    fn closed_self_loops_stay_on_their_own_branches() {
        let blocks = vec![
            test_below_10(0, 0, 1, 6),
            test_below_10(1, 1, 2, 3),
            block(2, vec![bump(2)], IrTerminator::Goto(2)),
            test_below_10(3, 3, 4, 5),
            block(4, vec![bump(4)], IrTerminator::Goto(4)),
            block(5, vec![bump(0)], IrTerminator::Goto(0)),
            mk_block(6, IrTerminator::Return(None), vec![]),
        ];
        assert_eq!(
            shape(&structured(blocks)),
            "while { if { loop { v2 } } if { loop { v4 } } v0 } return"
        );
    }

    fn search_with_two_exit_loops() -> Vec<IrBlock> {
        // On a match, process the cached entries and return. Only exhausting the search
        // runs the second loop and publishes its result.
        vec![
            test_below_10(0, 0, 1, 5),
            IrBlock {
                stmts: vec![bump(0)],
                ..test_below_10(1, 1, 0, 2)
            },
            block(2, vec![set(2, IrExpr::IntConst(0))], IrTerminator::Goto(3)),
            test_below_10(3, 2, 4, 8),
            block(4, vec![bump(3), bump(2)], IrTerminator::Goto(3)),
            block(5, vec![set(4, IrExpr::IntConst(0))], IrTerminator::Goto(6)),
            test_below_10(6, 4, 7, 9),
            block(7, vec![bump(5), bump(4)], IrTerminator::Goto(6)),
            mk_block(8, IrTerminator::Return(None), vec![]),
            block(9, vec![bump(6)], IrTerminator::Return(None)),
        ]
    }

    #[test]
    fn a_search_loop_can_return_after_processing_a_match_in_another_loop() {
        let result = structured(search_with_two_exit_loops());
        assert_eq!(
            shape(&result),
            "while { v0 if { for(v2;v2) { v3 } return } } for(v4;v4) { v5 } v6 return"
        );
        let StructuredStmt::While { cond: search, body } = &result[0] else {
            panic!("missing search loop");
        };
        let StructuredStmt::If { cond: hit, .. } = &body[1] else {
            panic!("missing match test");
        };
        let compare = |op, slot| IrCondition::IntCmp {
            op,
            lhs: local(slot),
            rhs: IrExpr::IntConst(10),
        };
        assert_eq!(*search, compare(CmpOp::Lt, 0));
        assert_eq!(*hit, compare(CmpOp::Ge, 1));
    }

    #[test]
    fn a_search_exit_with_a_handler_can_still_join_the_other_exit() {
        let mut blocks = search_with_two_exit_loops();
        // The successful-match loop may throw before recording its update. Its handler
        // switches to the cache-miss path, which cannot be seen from the normal edges.
        blocks[4].stmts.insert(
            0,
            set(
                3,
                IrExpr::BinOp {
                    op: lazarus_ir::BinOp::IDiv,
                    lhs: Box::new(local(3)),
                    rhs: Box::new(local(7)),
                    ty: IrType::Int,
                },
            ),
        );
        let handler = BlockExceptionEdge {
            catch_type: Some("java/lang/ArithmeticException".into()),
            handler_block: 10,
        };
        blocks[4].exception_edges.push(handler.clone());
        blocks.push(IrBlock {
            is_handler_entry: true,
            handler_catch_type: handler.catch_type.clone(),
            ..mk_block(10, IrTerminator::Goto(5), vec![])
        });
        let result = structured(blocks);
        assert!(
            !matches!(&result[..], [StructuredStmt::Dispatch { .. }]),
            "expected multi-exit loop with exceptional exit to structure cleanly: {result:?}"
        );
        // Both the exceptional exit (catching ArithmeticException -> goto 5) and the search-miss
        // exit structure cleanly without falling back to a dispatcher.
        assert!(
            format!("{result:?}").contains("ArithmeticException"),
            "expected ArithmeticException catch handler in structured output: {result:?}"
        );
    }

    #[test]
    fn two_entries_into_the_same_exit_loop_preserve_the_entry_point() {
        // One exit enters at the test, the other performs the update first. Treating both
        // as entry to the test would drop an observable update.
        let blocks = vec![
            test_below_10(0, 0, 1, 3),
            test_below_10(1, 1, 0, 2),
            test_below_10(2, 2, 3, 4),
            block(3, vec![bump(2)], IrTerminator::Goto(2)),
            mk_block(4, IrTerminator::Return(None), vec![]),
        ];
        let result = structured(blocks);
        let [StructuredStmt::Dispatch { cases, .. }] = &result[..] else {
            panic!("expected a dispatcher for the two-entry cycle: {result:?}");
        };
        assert!(matches!(
            cases[0].terminator,
            IrTerminator::CondBranch {
                false_target: 3,
                ..
            }
        ));
        assert!(matches!(
            cases[1].terminator,
            IrTerminator::CondBranch {
                false_target: 2,
                ..
            }
        ));
        assert_eq!(cases[3].stmts, [bump(2)]);
    }

    /// The statements as `v<slot>` assignments, `for(init;step)`, `while`, `loop`, `if`, jumps.
    fn shape(stmts: &[StructuredStmt]) -> String {
        let slot = |st: &IrStmt| match st {
            IrStmt::AssignLocal { dst, .. } => format!("v{}", dst.slot),
            _ => "ir".into(),
        };
        let parts: Vec<String> = stmts
            .iter()
            .map(|s| match s {
                StructuredStmt::Ir(st) => slot(st),
                StructuredStmt::If {
                    then_body,
                    else_body,
                    ..
                } if else_body.is_empty() => format!("if {{ {} }}", shape(then_body)),
                StructuredStmt::If {
                    then_body,
                    else_body,
                    ..
                } => format!(
                    "if {{ {} }} else {{ {} }}",
                    shape(then_body),
                    shape(else_body)
                ),
                StructuredStmt::For {
                    init, step, body, ..
                } => format!(
                    "for({};{}) {{ {} }}",
                    init.as_deref().map(slot).unwrap_or_default(),
                    step.as_deref().map(slot).unwrap_or_default(),
                    shape(body)
                ),
                StructuredStmt::While { body, .. } => format!("while {{ {} }}", shape(body)),
                StructuredStmt::Loop { body } => format!("loop {{ {} }}", shape(body)),
                StructuredStmt::Block(body) => format!("{{ {} }}", shape(body)),
                StructuredStmt::Labeled { label, body } => {
                    format!("L{label}: {}", shape(std::slice::from_ref(body)))
                }
                StructuredStmt::Break => "break".into(),
                StructuredStmt::BreakLabel(l) => format!("break L{l}"),
                StructuredStmt::Continue => "continue".into(),
                StructuredStmt::ContinueLabel(l) => format!("continue L{l}"),
                StructuredStmt::Return(_) => "return".into(),
                other => format!("{other:?}"),
            })
            .collect();
        parts.join(" ")
    }

    #[test]
    fn an_inner_loop_ends_at_the_outer_loops_step() {
        // for (i...) { for (j...) { for (k...) { w = 1; } } }, each test at the bottom: an
        // inner test fails into the step of the loop around it
        let blocks = vec![
            block(0, vec![set(1, IrExpr::IntConst(0))], IrTerminator::Goto(9)),
            block(1, vec![set(2, IrExpr::IntConst(0))], IrTerminator::Goto(7)),
            block(2, vec![set(5, IrExpr::IntConst(0))], IrTerminator::Goto(4)),
            block(
                3,
                vec![set(3, IrExpr::IntConst(1)), bump(5)],
                IrTerminator::Goto(4),
            ),
            test_below_10(4, 5, 3, 6),
            block(6, vec![bump(2)], IrTerminator::Goto(7)),
            test_below_10(7, 2, 2, 8),
            block(8, vec![bump(1)], IrTerminator::Goto(9)),
            test_below_10(9, 1, 1, 10),
            mk_block(10, IrTerminator::Return(None), vec![]),
        ];
        assert_eq!(
            shape(&structured(blocks)),
            "for(v1;v1) { for(v2;v2) { for(v5;v5) { v3 } } } return"
        );
    }

    #[test]
    fn a_break_out_of_an_inner_loop_lands_before_the_outer_loops_step() {
        // for (i = 0; i < 10; i++) {
        //     v = 0;
        //     for (y = 0; y < 10; y++) { if (hit) { v = 1; break; } }
        //     w = v;
        // }
        // with `hit` tested as `h == 0` going on to `y++`, as javac writes `if (hit)`
        let blocks = vec![
            block(0, vec![set(1, IrExpr::IntConst(0))], IrTerminator::Goto(7)),
            block(
                1,
                vec![set(4, IrExpr::IntConst(0)), set(2, IrExpr::IntConst(0))],
                IrTerminator::Goto(4),
            ),
            mk_block(
                2,
                IrTerminator::CondBranch {
                    cond: dummy_cond(),
                    true_target: 6,
                    false_target: 3,
                },
                vec![],
            ),
            block(3, vec![set(4, IrExpr::IntConst(1))], IrTerminator::Goto(5)),
            test_below_10(4, 2, 2, 5),
            block(5, vec![set(3, local(4)), bump(1)], IrTerminator::Goto(7)),
            block(6, vec![bump(2)], IrTerminator::Goto(4)),
            test_below_10(7, 1, 1, 8),
            mk_block(8, IrTerminator::Return(None), vec![]),
        ];
        assert_eq!(
            shape(&structured(blocks)),
            "for(v1;v1) { v4 for(v2;v2) { if { v4 break } } v3 } return"
        );
    }

    #[test]
    fn early_exit_stages_use_labeled_block_without_exponential_duplication() {
        // Outer branch `if (v4 == 0) { <12 stages with early jump to merge>; merge: ... } after:`
        // (mirrors `client.ac` loading stages inside an outer branch). Without a labeled block,
        // naive merge selection duplicates the suffix 2^12 times and hits `node_budget`.
        let stages = 12u32;
        let outer = 100u32;
        let alt = 101u32;
        let after = 102u32;
        let merge = stages * 3;
        let cond_on = |slot: u16, k: i32| IrCondition::IntCmp {
            op: CmpOp::Eq,
            lhs: local(slot),
            rhs: IrExpr::IntConst(k),
        };
        let mut blocks = vec![
            mk_block(
                outer,
                IrTerminator::CondBranch {
                    cond: cond_on(4, 0),
                    true_target: 0,
                    false_target: alt,
                },
                vec![],
            ),
            block(
                alt,
                vec![set(1, IrExpr::IntConst(-1))],
                IrTerminator::Goto(after),
            ),
        ];
        for i in 0..stages {
            let entry = i * 3;
            let body = i * 3 + 1;
            let early = i * 3 + 2;
            let next = (i + 1) * 3;
            blocks.push(mk_block(
                entry,
                IrTerminator::CondBranch {
                    cond: cond_on(0, i as i32),
                    true_target: body,
                    false_target: next,
                },
                vec![],
            ));
            blocks.push(mk_block(
                body,
                IrTerminator::CondBranch {
                    cond: cond_on(3, i as i32),
                    true_target: early,
                    false_target: next,
                },
                vec![],
            ));
            blocks.push(block(
                early,
                vec![set(1, IrExpr::IntConst(i as i32))],
                IrTerminator::Goto(merge),
            ));
        }
        blocks.push(block(
            merge,
            vec![set(2, IrExpr::IntConst(99))],
            IrTerminator::Goto(after),
        ));
        // Non-terminal `after` block (contains a loop before returning) so `outer` merges at `after`.
        blocks.push(test_below_10(after, 5, after + 1, after + 2));
        blocks.push(block(after + 1, vec![bump(5)], IrTerminator::Goto(after)));
        blocks.push(mk_block(after + 2, IrTerminator::Return(None), vec![]));

        let result = structured(blocks);
        assert!(
            !matches!(result.as_slice(), [StructuredStmt::Dispatch { .. }]),
            "expected labeled block without dispatcher fallback: {result:?}"
        );
        let StructuredStmt::If { then_body, .. } = &result[0] else {
            panic!("expected outer If: {result:?}");
        };
        assert!(
            matches!(
                then_body.first(),
                Some(StructuredStmt::Labeled { label, body })
                    if matches!(body.as_ref(), StructuredStmt::Block(stmts) if contains_label_jump(stmts, *label))
            ),
            "expected Labeled(Block) with break inside outer branch: {then_body:?}"
        );
    }

    #[test]
    fn try_catch_handler_skipping_normal_exit_uses_labeled_block() {
        // Outer `if (v4 == 0) { try { v1 = v1 / v2; } catch (URISyntaxException) { v2 = 2; goto 3; } v1 = 3; 3: v2 = 9; } after: return;`
        // (mirrors `fla.run` inner `try` whose `catch` skips past `try_normal_exit` to a later join).
        let may_throw = set(
            1,
            IrExpr::BinOp {
                op: lazarus_ir::BinOp::IDiv,
                lhs: Box::new(local(1)),
                rhs: Box::new(local(2)),
                ty: IrType::Int,
            },
        );
        let blocks = vec![
            mk_block(
                10,
                IrTerminator::CondBranch {
                    cond: IrCondition::IntCmp {
                        op: CmpOp::Eq,
                        lhs: local(4),
                        rhs: IrExpr::IntConst(0),
                    },
                    true_target: 0,
                    false_target: 11,
                },
                vec![],
            ),
            block(
                11,
                vec![set(1, IrExpr::IntConst(-1))],
                IrTerminator::Goto(4),
            ),
            IrBlock {
                stmts: vec![may_throw],
                exception_edges: vec![BlockExceptionEdge {
                    catch_type: Some("java/net/URISyntaxException".into()),
                    handler_block: 2,
                }],
                ..mk_block(0, IrTerminator::Goto(1), vec![])
            },
            block(1, vec![set(1, IrExpr::IntConst(3))], IrTerminator::Goto(3)),
            IrBlock {
                stmts: vec![set(2, IrExpr::IntConst(2))],
                is_handler_entry: true,
                handler_catch_type: Some("java/net/URISyntaxException".into()),
                ..mk_block(2, IrTerminator::Goto(3), vec![])
            },
            block(3, vec![set(2, IrExpr::IntConst(9))], IrTerminator::Goto(4)),
            // Non-terminal `4` block so the outer `if` merges at `4` (`outer_stop = Some(4)`).
            test_below_10(4, 5, 5, 6),
            block(5, vec![bump(5)], IrTerminator::Goto(4)),
            mk_block(6, IrTerminator::Return(None), vec![]),
        ];
        let result = structured(blocks);
        assert!(
            !matches!(result.as_slice(), [StructuredStmt::Dispatch { .. }]),
            "expected labeled block around try/catch: {result:?}"
        );
        let StructuredStmt::If { then_body, .. } = &result[0] else {
            panic!("expected outer If: {result:?}");
        };
        assert!(
            matches!(
                then_body.first(),
                Some(StructuredStmt::Labeled { label, body })
                    if matches!(body.as_ref(), StructuredStmt::Block(stmts) if stmts.len() == 2 && contains_label_jump(stmts, *label))
            ),
            "expected Labeled(Block([TryCatch, work])) with break: {then_body:?}"
        );
    }

    #[test]
    fn covered_inner_try_with_hierarchy_nests_cleanly() {
        // Outermost try catches (ThreadDeath -> 5, Throwable -> 6).
        // Middle try catches (MyIOEx -> 4, ThreadDeath -> 5, Throwable -> 6).
        // Inner try catches (Exception -> 2, ThreadDeath -> 5, Throwable -> 6), where MyIOEx
        // extends java/io/IOException (covered by Exception via ClassHierarchy).
        let mut hierarchy = ClassHierarchy::default();
        hierarchy.insert_superclass("MyIOEx", "java/io/IOException");
        let may_throw = |slot: u16| {
            set(
                slot,
                IrExpr::BinOp {
                    op: lazarus_ir::BinOp::IDiv,
                    lhs: Box::new(local(slot)),
                    rhs: Box::new(local(3)),
                    ty: IrType::Int,
                },
            )
        };
        let td = BlockExceptionEdge {
            catch_type: Some("java/lang/ThreadDeath".into()),
            handler_block: 5,
        };
        let thr = BlockExceptionEdge {
            catch_type: Some("java/lang/Throwable".into()),
            handler_block: 6,
        };
        let base = vec![td.clone(), thr.clone()];
        let outer = vec![
            BlockExceptionEdge {
                catch_type: Some("MyIOEx".into()),
                handler_block: 4,
            },
            td.clone(),
            thr.clone(),
        ];
        let inner = vec![
            BlockExceptionEdge {
                catch_type: Some("java/lang/Exception".into()),
                handler_block: 2,
            },
            td.clone(),
            thr.clone(),
        ];
        let method = IrMethod {
            class_name: "Test".into(),
            method_name: "run".into(),
            descriptor: "()V".into(),
            is_static: true,
            params: vec![],
            return_type: lazarus_classfile::ReturnType::Void,
            blocks: vec![
                IrBlock {
                    stmts: vec![may_throw(0)],
                    exception_edges: base.clone(),
                    ..mk_block(9, IrTerminator::Goto(0), vec![])
                },
                IrBlock {
                    stmts: vec![may_throw(1)],
                    exception_edges: outer.clone(),
                    ..mk_block(0, IrTerminator::Goto(1), vec![])
                },
                IrBlock {
                    stmts: vec![may_throw(1)],
                    exception_edges: inner,
                    ..mk_block(1, IrTerminator::Goto(3), vec![])
                },
                IrBlock {
                    stmts: vec![set(2, IrExpr::IntConst(2))],
                    exception_edges: outer.clone(),
                    is_handler_entry: true,
                    handler_catch_type: Some("java/lang/Exception".into()),
                    ..mk_block(2, IrTerminator::Goto(3), vec![])
                },
                IrBlock {
                    exception_edges: outer,
                    ..mk_block(3, IrTerminator::Return(None), vec![])
                },
                IrBlock {
                    exception_edges: base,
                    is_handler_entry: true,
                    handler_catch_type: Some("MyIOEx".into()),
                    ..mk_block(4, IrTerminator::Return(None), vec![])
                },
                IrBlock {
                    is_handler_entry: true,
                    handler_catch_type: Some("java/lang/ThreadDeath".into()),
                    ..mk_block(5, IrTerminator::Return(None), vec![])
                },
                IrBlock {
                    is_handler_entry: true,
                    handler_catch_type: Some("java/lang/Throwable".into()),
                    ..mk_block(6, IrTerminator::Return(None), vec![])
                },
            ],
            locals: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
        };
        let result = structure_method_with_options(&method, None, Some(&hierarchy));
        assert!(
            !matches!(result.as_slice(), [StructuredStmt::Dispatch { .. }]),
            "expected nested TryCatch without dispatcher: {result:?}"
        );
        assert!(
            matches!(result.first(), Some(StructuredStmt::TryCatch { .. })),
            "expected TryCatch: {result:?}"
        );
    }

    #[test]
    fn norm_ex_edges_does_not_leak_handler_edges_past_uncovered_outer_catch() {
        // Outer `try` catches `IOException -> 3` (whose handler `3` itself catches `Exception -> 4`).
        // Inner `try` catches `Exception -> 2` (whose handler `2` sits inside `IOException -> 3`).
        // Normalization should make inner `1` `[Exception -> 2, IOException -> 3]` so it nests
        // inside `[IOException -> 3]`, without leaking `Exception -> 4` from handler `3`.
        let may_throw = |slot: u16| {
            set(
                slot,
                IrExpr::BinOp {
                    op: lazarus_ir::BinOp::IDiv,
                    lhs: Box::new(local(slot)),
                    rhs: Box::new(local(3)),
                    ty: IrType::Int,
                },
            )
        };
        let io_edge = BlockExceptionEdge {
            catch_type: Some("java/io/IOException".into()),
            handler_block: 3,
        };
        let ex2_edge = BlockExceptionEdge {
            catch_type: Some("java/lang/Exception".into()),
            handler_block: 2,
        };
        let ex4_edge = BlockExceptionEdge {
            catch_type: Some("java/lang/Exception".into()),
            handler_block: 4,
        };
        let blocks = vec![
            IrBlock {
                stmts: vec![may_throw(0)],
                exception_edges: vec![io_edge.clone()],
                ..mk_block(0, IrTerminator::Goto(1), vec![])
            },
            IrBlock {
                stmts: vec![may_throw(1)],
                exception_edges: vec![ex2_edge],
                ..mk_block(1, IrTerminator::Goto(5), vec![])
            },
            IrBlock {
                stmts: vec![set(2, IrExpr::IntConst(2))],
                exception_edges: vec![io_edge.clone()],
                is_handler_entry: true,
                handler_catch_type: Some("java/lang/Exception".into()),
                ..mk_block(2, IrTerminator::Goto(5), vec![])
            },
            IrBlock {
                stmts: vec![may_throw(2)],
                exception_edges: vec![ex4_edge],
                is_handler_entry: true,
                handler_catch_type: Some("java/io/IOException".into()),
                ..mk_block(3, IrTerminator::Goto(5), vec![])
            },
            IrBlock {
                stmts: vec![set(2, IrExpr::IntConst(4))],
                is_handler_entry: true,
                handler_catch_type: Some("java/lang/Exception".into()),
                ..mk_block(4, IrTerminator::Goto(5), vec![])
            },
            mk_block(5, IrTerminator::Return(None), vec![]),
        ];
        let result = structured(blocks);
        assert!(
            !matches!(result.as_slice(), [StructuredStmt::Dispatch { .. }]),
            "expected nested TryCatch without dispatcher: {result:?}"
        );
        assert!(
            matches!(result.first(), Some(StructuredStmt::TryCatch { .. })),
            "expected TryCatch: {result:?}"
        );
    }
}
