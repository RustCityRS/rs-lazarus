//! Moving static fields together with the `<clinit>` code that initialises them.
//!
//! A mapping file may send a field to another class while its initialiser is linked to others:
//! aliases (`current = english`), tables built through a temporary (`t[0] = jan; months = t`) and
//! sizes (`chatX = new int[maxChats]`). The unit of movement here is one `PutStatic` plus the
//! statements that build its value. Units are removed from the source `<clinit>` and merged into
//! the destination's, ordered so that every static is assigned before it is read.
//!
//! A field stays where it is when moving it could change a value that some statement sees. The
//! plan is made without touching anything, so that a blocked field is blocked as a whole.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lazarus_ir::{
    ClassHierarchy, IrBlock, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, IrType, LocalVar,
    MethodKey, StackReg, StaticFieldKey,
};

use super::collect_usage_method;

/// The statements of one `<clinit>` block that initialise one static field, or several that are
/// assigned the same object (`a = b = new X()`) and go to the same class.
#[derive(Debug, Clone)]
struct InitUnit {
    src: String,
    block: usize,
    /// Ascending statement indices; the last one is a `PutStatic`.
    stmts: Vec<usize>,
    /// Further fields this unit assigns.
    also: Vec<StaticFieldKey>,
}

/// How a field's initialiser can be moved.
enum Found {
    /// `<clinit>` never assigns it.
    Nothing,
    Unit(InitUnit),
    /// Only assigns the default value, in code that stays: `(block, statement)` to delete.
    Redundant(usize, usize),
}

/// What can be moved, and the new body of every `<clinit>` that changes.
#[derive(Debug, Default)]
pub(super) struct LinkedInitPlan {
    /// Fields that can be moved (with their initialiser, if `<clinit>` has one).
    pub movable: HashSet<StaticFieldKey>,
    /// Fields that have to stay, with the reason.
    pub blocked: BTreeMap<StaticFieldKey, &'static str>,
    units: HashMap<StaticFieldKey, InitUnit>,
    /// Fields that are assigned by another field's unit, and so move or stay with that field.
    shared_with: HashMap<StaticFieldKey, StaticFieldKey>,
    /// `(field, source class, block, statement)` of default-value writes that are deleted.
    redundant: Vec<(StaticFieldKey, String, usize, usize)>,
    /// Destination class -> its `<clinit>` statements in the order they must run.
    schedules: BTreeMap<String, Vec<Piece>>,
    /// Code that fills moving arrays; it leaves while all of its fields can.
    fills: Vec<Fill>,
    /// Field -> the fill it is in.
    fill_of: HashMap<StaticFieldKey, usize>,
    /// Why an array's fill cannot leave its initialiser.
    fill_failures: HashMap<StaticFieldKey, &'static str>,
}

/// An entry of a destination's schedule.
#[derive(Debug, Clone)]
enum Piece {
    /// Statement of the destination's own entry block.
    Own(usize),
    /// A unit coming from another class.
    Incoming(StaticFieldKey),
    /// A fill coming from another class.
    Fill(usize),
}

fn key_of(field: &lazarus_classfile::MemberRef) -> StaticFieldKey {
    (
        field.owner.clone(),
        field.name.clone(),
        field.descriptor.clone(),
    )
}

// ---- IR walking ---------------------------------------------------------------------------

fn walk_expr(expr: &mut IrExpr, f: &mut dyn FnMut(&mut IrExpr)) {
    f(expr);
    match expr {
        IrExpr::BinOp { lhs, rhs, .. } => {
            walk_expr(lhs, f);
            walk_expr(rhs, f);
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => walk_expr(operand, f),
        IrExpr::GetField { receiver, .. } | IrExpr::PostIncField { receiver, .. } => {
            walk_expr(receiver, f)
        }
        IrExpr::ArrayLoad { array, index, .. } => {
            walk_expr(array, f);
            walk_expr(index, f);
        }
        IrExpr::Invoke { receiver, args, .. } => {
            if let Some(r) = receiver {
                walk_expr(r, f);
            }
            args.iter_mut().for_each(|a| walk_expr(a, f));
        }
        IrExpr::NewObject { args, .. }
        | IrExpr::NewExternal { args, .. }
        | IrExpr::ArrayInit { elements: args, .. }
        | IrExpr::MultiANewArray { dims: args, .. }
        | IrExpr::StringConcat(args) => args.iter_mut().for_each(|a| walk_expr(a, f)),
        IrExpr::Ternary {
            cond,
            then_expr,
            else_expr,
            ..
        } => {
            walk_cond(cond, f);
            walk_expr(then_expr, f);
            walk_expr(else_expr, f);
        }
        IrExpr::Null
        | IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_)
        | IrExpr::StringConst(_)
        | IrExpr::ClassConst(_)
        | IrExpr::This(_)
        | IrExpr::Local(..)
        | IrExpr::Temp(..)
        | IrExpr::StackReg(..)
        | IrExpr::Alloc(_)
        | IrExpr::GetStatic { .. }
        | IrExpr::PostIncStatic { .. }
        | IrExpr::PostIncLocal { .. } => {}
    }
}

fn walk_cond(cond: &mut IrCondition, f: &mut dyn FnMut(&mut IrExpr)) {
    match cond {
        IrCondition::IntCmp { lhs, rhs, .. } | IrCondition::RefCmp { lhs, rhs, .. } => {
            walk_expr(lhs, f);
            walk_expr(rhs, f);
        }
        IrCondition::IsNull { expr, .. } => walk_expr(expr, f),
        IrCondition::And(a, b) | IrCondition::Or(a, b) => {
            walk_cond(a, f);
            walk_cond(b, f);
        }
    }
}

fn walk_stmt(stmt: &mut IrStmt, f: &mut dyn FnMut(&mut IrExpr)) {
    match stmt {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => walk_expr(value, f),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            walk_expr(array, f);
            walk_expr(index, f);
            walk_expr(value, f);
        }
        IrStmt::PutField {
            receiver, value, ..
        } => {
            walk_expr(receiver, f);
            walk_expr(value, f);
        }
    }
}

/// What one statement refers to.
#[derive(Debug, Default, Clone)]
struct Refs {
    /// Statics whose value the statement uses.
    reads: HashSet<StaticFieldKey>,
    writes: Option<StaticFieldKey>,
    /// Embedded increments and further assignments of a combined unit.
    also_writes: Vec<StaticFieldKey>,
    /// Receivers of embedded instance field increments.
    incremented: Vec<Option<Root>>,
    calls: Vec<MethodKey>,
    temps: HashSet<u32>,
    /// Uses locals, stack registers or field increments, so it cannot move on its own.
    pinned: bool,
}

impl Refs {
    fn note(&mut self, expr: &IrExpr) {
        match expr {
            IrExpr::GetStatic { field, .. } => {
                self.reads.insert(key_of(field));
            }
            IrExpr::PostIncStatic { field, .. } => {
                self.reads.insert(key_of(field));
                self.also_writes.push(key_of(field));
                self.pinned = true;
            }
            IrExpr::PostIncField { receiver, .. } => {
                self.incremented.push(root_of(receiver));
                self.pinned = true;
            }
            IrExpr::Invoke { method, .. } => self.calls.push((
                method.owner.clone(),
                method.name.clone(),
                method.descriptor.clone(),
            )),
            IrExpr::Temp(id, _) => {
                self.temps.insert(*id);
            }
            IrExpr::Local(..) | IrExpr::StackReg(..) | IrExpr::PostIncLocal { .. } => {
                self.pinned = true;
            }
            _ => {}
        }
    }
}

fn refs_of(stmt: &IrStmt) -> Refs {
    let mut refs = Refs::default();
    match stmt {
        IrStmt::PutStatic { field, .. } => refs.writes = Some(key_of(field)),
        IrStmt::AssignTemp { id, .. } => {
            refs.temps.insert(*id);
        }
        IrStmt::AssignLocal { .. } | IrStmt::AssignStackReg { .. } => refs.pinned = true,
        _ => {}
    }
    walk_stmt(&mut stmt.clone(), &mut |e| refs.note(e));
    refs
}

fn term_refs(term: &IrTerminator) -> Refs {
    let mut refs = Refs::default();
    walk_term(&mut term.clone(), &mut |e| refs.note(e));
    refs
}

fn terminator_reads(term: &IrTerminator) -> HashSet<StaticFieldKey> {
    term_refs(term).reads
}

/// Blocks that run exactly once whenever the method returns normally.
fn blocks_run_once(method: &IrMethod) -> Vec<bool> {
    if method.blocks.iter().any(|b| !b.exception_edges.is_empty()) {
        return vec![false; method.blocks.len()];
    }
    run_once(method)
}

/// Blocks an initialiser can be cut at: each runs exactly once whenever the method returns
/// normally, and outside every `try` and handler.
fn cut_blocks(method: &IrMethod) -> Vec<bool> {
    run_once(method)
        .into_iter()
        .zip(&method.blocks)
        .map(|(once, b)| once && b.exception_edges.is_empty() && !b.is_handler_entry)
        .collect()
}

/// The successors of every block by index, handlers included.
fn successor_indices(method: &IrMethod) -> Vec<Vec<usize>> {
    let index: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    method
        .blocks
        .iter()
        .map(|b| {
            let handlers = b.exception_edges.iter().map(|e| e.handler_block);
            b.terminator
                .successors()
                .into_iter()
                .chain(handlers)
                .filter_map(|id| index.get(&id).copied())
                .collect()
        })
        .collect()
}

/// Blocks that are in no cycle and on every way to a normal return, following handlers too.
fn run_once(method: &IrMethod) -> Vec<bool> {
    let n = method.blocks.len();
    let successors = successor_indices(method);
    // is `goal` reachable from the successors of `from` / from the entry, never entering `avoid`?
    let reaches = |starts: Vec<usize>, avoid: Option<usize>, goal: &dyn Fn(usize) -> bool| {
        let mut seen = vec![false; n];
        let mut stack = starts;
        while let Some(b) = stack.pop() {
            if Some(b) == avoid || std::mem::replace(&mut seen[b], true) {
                continue;
            }
            if goal(b) {
                return true;
            }
            stack.extend(successors[b].iter().copied());
        }
        false
    };
    (0..n)
        .map(|b| {
            let in_cycle = reaches(successors[b].clone(), None, &|x| x == b);
            let skippable = reaches(vec![0], Some(b), &|x| {
                matches!(method.blocks[x].terminator, IrTerminator::Return(_))
            });
            !in_cycle && !skippable
        })
        .collect()
}

/// Can statements go in front of the entry block? It must run once, as the first thing, outside
/// every `try`: nothing may jump back to it, and no handler may cover it.
fn open_at_the_front(method: &IrMethod) -> bool {
    let Some(entry) = method.blocks.first() else {
        return false;
    };
    entry.exception_edges.is_empty()
        && !method.blocks.iter().any(|block| {
            let jumps_back = match &block.terminator {
                IrTerminator::Goto(target) => *target == entry.id,
                IrTerminator::CondBranch {
                    true_target,
                    false_target,
                    ..
                } => *true_target == entry.id || *false_target == entry.id,
                IrTerminator::Switch {
                    cases,
                    default_target,
                    ..
                } => *default_target == entry.id || cases.iter().any(|case| case.1 == entry.id),
                _ => false,
            };
            jumps_back
                || block
                    .exception_edges
                    .iter()
                    .any(|edge| edge.handler_block == entry.id)
        })
}

// ---- cutting an initialiser into the pieces that run in turn ------------------------------

/// A value that flows between the statements of one method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Var {
    Local(LocalVar),
    Stack(StackReg),
    Temp(u32),
}

/// The variables a statement or terminator reads (`uses`), and the ones it sets.
#[derive(Debug, Default)]
struct VarRefs {
    uses: BTreeSet<Var>,
    defs: BTreeSet<Var>,
}

impl VarRefs {
    fn note(&mut self, expr: &IrExpr) {
        match expr {
            IrExpr::Local(local, _) => {
                self.uses.insert(Var::Local(*local));
            }
            IrExpr::StackReg(reg, _) => {
                self.uses.insert(Var::Stack(*reg));
            }
            IrExpr::Temp(id, _) => {
                self.uses.insert(Var::Temp(*id));
            }
            IrExpr::PostIncLocal { var, .. } => {
                self.uses.insert(Var::Local(*var));
                self.defs.insert(Var::Local(*var));
            }
            _ => {}
        }
    }

    /// What is live before, given what is live after.
    fn live_before(&self, after: &BTreeSet<Var>) -> BTreeSet<Var> {
        after
            .difference(&self.defs)
            .chain(&self.uses)
            .copied()
            .collect()
    }

    fn all(self) -> impl Iterator<Item = Var> {
        self.uses.into_iter().chain(self.defs)
    }
}

fn stmt_vars(stmt: &IrStmt) -> VarRefs {
    let mut refs = VarRefs::default();
    match stmt {
        IrStmt::AssignLocal { dst, .. } => {
            refs.defs.insert(Var::Local(*dst));
        }
        IrStmt::AssignStackReg { reg, .. } => {
            refs.defs.insert(Var::Stack(*reg));
        }
        IrStmt::AssignTemp { id, .. } => {
            refs.defs.insert(Var::Temp(*id));
        }
        _ => {}
    }
    walk_stmt(&mut stmt.clone(), &mut |e| refs.note(e));
    refs
}

fn term_vars(term: &IrTerminator) -> VarRefs {
    let mut refs = VarRefs::default();
    walk_term(&mut term.clone(), &mut |e| refs.note(e));
    refs
}

fn walk_term(term: &mut IrTerminator, f: &mut dyn FnMut(&mut IrExpr)) {
    match term {
        IrTerminator::CondBranch { cond, .. } => walk_cond(cond, f),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => walk_expr(expr, f),
        IrTerminator::Goto(_) | IrTerminator::Return(None) | IrTerminator::Unreachable => {}
    }
}

/// One piece of an initialiser, run once in its turn.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    /// Statement `.1` of block `.0`, a block that runs once outside every `try`.
    Stmt(usize, usize),
    /// What runs between two such blocks: the terminator of `from` leads into `blocks`
    /// (typically a loop, or a `try` with its handlers), and every way out of them enters `to`.
    /// `blocks` is empty when `from` only branches to `to`.
    Region {
        from: usize,
        to: usize,
        blocks: Vec<usize>,
    },
}

/// Cuts `method` into the pieces that run one after another, or `None` when its control flow is
/// not such a sequence (it leaves other than through its final `return`).
fn parts_of(method: &IrMethod) -> Option<Vec<Part>> {
    let cut = cut_blocks(method);
    if cut.first() != Some(&true) {
        return None;
    }
    let n = method.blocks.len();
    let successors = successor_indices(method);
    let flows_on = |b: usize| {
        matches!(
            method.blocks[b].terminator,
            IrTerminator::Goto(_) | IrTerminator::CondBranch { .. } | IrTerminator::Switch { .. }
        )
    };
    let mut reachable = vec![false; n];
    let mut stack = vec![0];
    while let Some(b) = stack.pop() {
        if !std::mem::replace(&mut reachable[b], true) {
            stack.extend(successors[b].iter().copied());
        }
    }

    let mut parts = Vec::new();
    let mut covered = vec![false; n];
    let mut b = 0;
    loop {
        covered[b] = true;
        parts.extend((0..method.blocks[b].stmts.len()).map(|s| Part::Stmt(b, s)));
        if matches!(method.blocks[b].terminator, IrTerminator::Return(None)) {
            break;
        }
        if !flows_on(b) {
            return None;
        }
        // the blocks before the next cut, handlers included
        let mut inside = BTreeSet::new();
        let mut next = BTreeSet::new();
        let mut stack = successors[b].clone();
        while let Some(x) = stack.pop() {
            if cut[x] {
                next.insert(x);
            } else if inside.insert(x) {
                if !flows_on(x) {
                    return None;
                }
                stack.extend(successors[x].iter().copied());
            }
        }
        let &[to] = next.iter().copied().collect::<Vec<_>>().as_slice() else {
            return None;
        };
        if covered[to] {
            return None;
        }
        // entered only through `b`
        for x in (0..n).filter(|&x| reachable[x] && x != b && !inside.contains(&x)) {
            if successors[x].iter().any(|y| inside.contains(y)) {
                return None;
            }
        }
        if !inside.is_empty() || !matches!(method.blocks[b].terminator, IrTerminator::Goto(_)) {
            inside.iter().for_each(|&x| covered[x] = true);
            parts.push(Part::Region {
                from: b,
                to,
                blocks: inside.into_iter().collect(),
            });
        }
        b = to;
    }
    (0..n).all(|b| covered[b] || !reachable[b]).then_some(parts)
}

/// The variables live in front of each part, and after the last one.
fn live_between(method: &IrMethod, parts: &[Part]) -> Vec<BTreeSet<Var>> {
    let mut live = vec![BTreeSet::new(); parts.len() + 1];
    for (i, part) in parts.iter().enumerate().rev() {
        live[i] = match part {
            Part::Stmt(b, s) => stmt_vars(&method.blocks[*b].stmts[*s]).live_before(&live[i + 1]),
            Part::Region { from, to, blocks } => {
                region_live_in(method, *from, *to, blocks, &live[i + 1])
            }
        };
    }
    live
}

/// What is live where a region is entered (before the terminator of `from`), given what is live
/// where it leaves to `to`. A handler may take over anywhere in the blocks it covers, so what it
/// needs is live all through them.
fn region_live_in(
    method: &IrMethod,
    from: usize,
    to: usize,
    blocks: &[usize],
    after: &BTreeSet<Var>,
) -> BTreeSet<Var> {
    let index: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let to_id = method.blocks[to].id;
    let mut live_in: HashMap<usize, BTreeSet<Var>> =
        blocks.iter().map(|&b| (b, BTreeSet::new())).collect();
    let live_at = |ids: &mut dyn Iterator<Item = u32>, live_in: &HashMap<usize, BTreeSet<Var>>| {
        let mut out = BTreeSet::new();
        for id in ids {
            if id == to_id {
                out.extend(after.iter().copied());
            } else if let Some(live) = index.get(&id).and_then(|b| live_in.get(b)) {
                out.extend(live.iter().copied());
            }
        }
        out
    };
    loop {
        let mut changed = false;
        for &b in blocks.iter().rev() {
            let block = &method.blocks[b];
            let handlers = live_at(
                &mut block.exception_edges.iter().map(|e| e.handler_block),
                &live_in,
            );
            let out = live_at(&mut block.terminator.successors().into_iter(), &live_in);
            let mut live = term_vars(&block.terminator).live_before(&out);
            live.extend(handlers.iter().copied());
            for stmt in block.stmts.iter().rev() {
                live = stmt_vars(stmt).live_before(&live);
                live.extend(handlers.iter().copied());
            }
            if live_in[&b] != live {
                live_in.insert(b, live);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let entry = &method.blocks[from].terminator;
    term_vars(entry).live_before(&live_at(&mut entry.successors().into_iter(), &live_in))
}

/// What an array or object expression hangs off: a static (`table`, `table[i]`, `(T) table[i]`),
/// a variable, or an object made right there. `None` (from [`root_of`]) is anything else.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Root {
    Static(StaticFieldKey),
    Var(Var),
    Fresh,
}

fn root_of(expr: &IrExpr) -> Option<Root> {
    match expr {
        IrExpr::GetStatic { field, .. } => Some(Root::Static(key_of(field))),
        IrExpr::ArrayLoad { array, .. } => root_of(array),
        IrExpr::CheckCast { expr, .. } => root_of(expr),
        IrExpr::Local(local, _) => Some(Root::Var(Var::Local(*local))),
        IrExpr::StackReg(reg, _) => Some(Root::Var(Var::Stack(*reg))),
        IrExpr::Temp(id, _) => Some(Root::Var(Var::Temp(*id))),
        IrExpr::NewArray { .. }
        | IrExpr::MultiANewArray { .. }
        | IrExpr::ArrayInit { .. }
        | IrExpr::NewObject { .. }
        | IrExpr::NewExternal { .. }
        | IrExpr::Null => Some(Root::Fresh),
        _ => None,
    }
}

/// The statics each variable may hang off, over the assignments of `parts`: empty when it only
/// ever holds new objects, `None` when it may hold anything.
type Holdings = HashMap<Var, Option<BTreeSet<StaticFieldKey>>>;

fn holdings<'a>(parts: impl Iterator<Item = &'a PartRefs> + Clone) -> Holdings {
    let mut holds = Holdings::new();
    loop {
        let mut changed = false;
        for (var, root) in parts.clone().flat_map(|p| &p.assigns) {
            let more = hangs_off(root.as_ref(), &holds);
            let now = holds.entry(*var).or_insert_with(|| Some(BTreeSet::new()));
            let next = match (now.clone(), more) {
                (Some(mut all), Some(more)) => {
                    all.extend(more);
                    Some(all)
                }
                _ => None,
            };
            if *now != next {
                *now = next;
                changed = true;
            }
        }
        if !changed {
            return holds;
        }
    }
}

/// The statics `root` may hang off; `None` when it may be anything.
fn hangs_off(root: Option<&Root>, holds: &Holdings) -> Option<BTreeSet<StaticFieldKey>> {
    match root? {
        Root::Static(field) => Some(BTreeSet::from([field.clone()])),
        Root::Fresh => Some(BTreeSet::new()),
        // not assigned (yet): it adds nothing
        Root::Var(var) => holds
            .get(var)
            .cloned()
            .unwrap_or_else(|| Some(BTreeSet::new())),
    }
}

/// What a part refers to.
#[derive(Debug, Default)]
struct PartRefs {
    reads: HashSet<StaticFieldKey>,
    writes: HashSet<StaticFieldKey>,
    calls: Vec<MethodKey>,
    /// What each changed array or object hangs off (`table[i] = ...`, `t[i].x = ...`), `None`
    /// where it is anything else.
    changes: Vec<Option<Root>>,
    /// Every assignment of a variable, with what its value hangs off.
    assigns: Vec<(Var, Option<Root>)>,
    monitors: bool,
    vars: BTreeSet<Var>,
}

impl PartRefs {
    fn add_stmt(&mut self, stmt: &IrStmt) {
        self.add(refs_of(stmt));
        match stmt {
            IrStmt::ArrayStore { array, .. } => self.changes.push(root_of(array)),
            IrStmt::PutField { receiver, .. } => self.changes.push(root_of(receiver)),
            IrStmt::MonitorEnter(_) | IrStmt::MonitorExit(_) => self.monitors = true,
            IrStmt::AssignLocal { dst, value } => {
                self.assigns.push((Var::Local(*dst), root_of(value)));
            }
            IrStmt::AssignStackReg { reg, value, .. } => {
                self.assigns.push((Var::Stack(*reg), root_of(value)));
            }
            IrStmt::AssignTemp { id, value, .. } => {
                self.assigns.push((Var::Temp(*id), root_of(value)));
            }
            _ => {}
        }
        // `i++` changes a number, never what a variable hangs off
        let vars = stmt_vars(stmt);
        self.vars.extend(vars.all());
    }

    fn add_term(&mut self, term: &IrTerminator) {
        self.add(term_refs(term));
        self.vars.extend(term_vars(term).all());
    }

    fn add(&mut self, refs: Refs) {
        self.reads.extend(refs.reads);
        self.writes.extend(refs.writes);
        self.writes.extend(refs.also_writes);
        self.changes.extend(refs.incremented);
        self.calls.extend(refs.calls);
    }
}

fn part_refs(method: &IrMethod, part: &Part) -> PartRefs {
    let mut out = PartRefs::default();
    match part {
        Part::Stmt(b, s) => out.add_stmt(&method.blocks[*b].stmts[*s]),
        Part::Region { from, blocks, .. } => {
            out.add_term(&method.blocks[*from].terminator);
            for &b in blocks {
                method.blocks[b].stmts.iter().for_each(|s| out.add_stmt(s));
                out.add_term(&method.blocks[b].terminator);
            }
        }
    }
    out
}

// ---- finding units ------------------------------------------------------------------------

fn is_default_value(descriptor: &str, value: &IrExpr) -> bool {
    match (descriptor, value) {
        ("Z" | "B" | "S" | "C" | "I", IrExpr::IntConst(0)) | ("J", IrExpr::LongConst(0)) => true,
        ("F", IrExpr::FloatConst(v)) => v.to_bits() == 0,
        ("D", IrExpr::DoubleConst(v)) => v.to_bits() == 0,
        (d, IrExpr::Null) => d.starts_with(['L', '[']),
        _ => false,
    }
}

/// The unit that initialises `field`. `goes_along` says whether another field has the same
/// destination, so that the two may share a unit.
fn find_unit(
    field: &StaticFieldKey,
    clinit: &IrMethod,
    goes_along: &dyn Fn(&StaticFieldKey) -> bool,
) -> Result<Found, &'static str> {
    let refs: Vec<Vec<Refs>> = clinit
        .blocks
        .iter()
        .map(|b| b.stmts.iter().map(refs_of).collect())
        .collect();
    let writes: Vec<(usize, usize)> = refs
        .iter()
        .enumerate()
        .flat_map(|(b, stmts)| {
            stmts
                .iter()
                .enumerate()
                .filter(|(_, r)| r.writes.as_ref() == Some(field))
                .map(move |(s, _)| (b, s))
        })
        .collect();
    let &[(block, put)] = writes.as_slice() else {
        return if writes.is_empty() {
            Ok(Found::Nothing)
        } else {
            Err("it is assigned more than once")
        };
    };
    let once = blocks_run_once(clinit);
    if !once[block] {
        let default = matches!(&clinit.blocks[block].stmts[put],
            IrStmt::PutStatic { value, .. } if is_default_value(&field.2, value));
        let read = refs.iter().enumerate().any(|(b, stmts)| {
            stmts.iter().any(|r| r.reads.contains(field))
                || terminator_reads(&clinit.blocks[b].terminator).contains(field)
        });
        return if default && !read {
            Ok(Found::Redundant(block, put))
        } else {
            Err("it is assigned inside a loop or a branch")
        };
    }
    let here = &refs[block];

    // pull in everything that builds the temporaries the assignment uses
    let mut temps = here[put].temps.clone();
    let mut members = BTreeSet::from([put]);
    loop {
        let before = (temps.len(), members.len());
        for (s, r) in here.iter().enumerate().take(put) {
            if r.writes.is_none() && !r.temps.is_disjoint(&temps) {
                members.insert(s);
                temps.extend(r.temps.iter().copied());
            }
        }
        if before == (temps.len(), members.len()) {
            break;
        }
    }
    // `a = b = value`: the other assignments of the same temporary come along
    let mut puts = BTreeMap::from([(put, field.clone())]);
    for (s, stmt) in clinit.blocks[block].stmts.iter().enumerate() {
        if let IrStmt::PutStatic {
            field: other,
            value: IrExpr::Temp(id, _),
        } = stmt
        {
            let other = key_of(other);
            let assigned_once = refs
                .iter()
                .flatten()
                .filter(|r| r.writes.as_ref() == Some(&other))
                .count()
                == 1;
            if s != put && temps.contains(id) && assigned_once && goes_along(&other) {
                members.insert(s);
                puts.insert(s, other);
            }
        }
    }
    for &s in &members {
        if here[s].pinned {
            return Err("its initialiser uses local variables");
        }
        let builds_a_temp = match &clinit.blocks[block].stmts[s] {
            IrStmt::AssignTemp { .. } => true,
            IrStmt::ArrayStore { array, .. } => matches!(array, IrExpr::Temp(..)),
            _ => puts.contains_key(&s),
        };
        if !builds_a_temp {
            return Err("its initialiser is mixed with other code");
        }
    }
    let defined: HashSet<u32> = members
        .iter()
        .filter_map(|&s| match &clinit.blocks[block].stmts[s] {
            IrStmt::AssignTemp { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    let shared = refs.iter().enumerate().any(|(b, stmts)| {
        stmts
            .iter()
            .enumerate()
            .any(|(s, r)| !(b == block && members.contains(&s)) && !r.temps.is_disjoint(&temps))
    });
    if shared || !temps.is_subset(&defined) {
        return Err("its initialiser shares a temporary value with other code");
    }

    // nothing may see a field before it is assigned...
    for (&at, written) in &puts {
        let read_in_block_before = (0..at).any(|s| here[s].reads.contains(written));
        let read_elsewhere = refs.iter().enumerate().any(|(b, stmts)| {
            b != block
                && (stmts.iter().any(|r| r.reads.contains(written))
                    || terminator_reads(&clinit.blocks[b].terminator).contains(written))
        });
        if read_in_block_before || (block != 0 && read_elsewhere) {
            return Err("it is read before it is assigned");
        }
    }
    // ...and nothing its value is made from may change afterwards
    let inputs: HashSet<&StaticFieldKey> = members.iter().flat_map(|&s| &here[s].reads).collect();
    let assigned_later = refs.iter().enumerate().any(|(b, stmts)| {
        stmts.iter().enumerate().any(|(s, r)| {
            let later = (b == block && s > put) || (b != block && block == 0);
            later && r.writes.as_ref().is_some_and(|w| inputs.contains(w))
        })
    });
    if assigned_later {
        return Err("a static its value is made from is assigned afterwards");
    }

    Ok(Found::Unit(InitUnit {
        src: field.0.clone(),
        block,
        stmts: members.into_iter().collect(),
        also: puts.into_values().filter(|other| other != field).collect(),
    }))
}

// ---- finding the code that sets statics up ------------------------------------------------

/// Code of one `<clinit>` that sets up statics the mapping sends to the same class: the loops
/// that fill a table whose allocation was hoisted into the field's declaration, or the control
/// flow and variables a value is computed with (`try { s = System.getProperty(..) } ...`). It
/// goes with the statics, whole and in its order; they stand or fall together.
#[derive(Debug, Clone)]
struct Fill {
    src: String,
    dst: String,
    /// Every static it sets up: arrays it fills and statics it assigns.
    fields: Vec<StaticFieldKey>,
    /// The statics it assigns.
    assigns: Vec<StaticFieldKey>,
    /// In the order they run, with the statements that set up their variables.
    parts: Vec<Part>,
}

/// Finds the code that sets up statics of `class` the mapping moves, and why some of it cannot
/// leave. `arrays` are the movable arrays whose contents the initialiser may still fill;
/// `computed` the statics no single statement initialises (each with where it goes). `in_units`
/// are the statements that are other fields' initialisers.
fn find_fills(
    class: &str,
    clinit: &IrMethod,
    arrays: &BTreeMap<StaticFieldKey, String>,
    computed: &BTreeMap<StaticFieldKey, String>,
    in_units: &HashSet<(usize, usize)>,
    calls: &mut CallReads,
) -> (Vec<Fill>, Vec<(StaticFieldKey, &'static str)>) {
    let mut fills = Vec::new();
    let mut failed = Vec::new();
    let dst_of = |f: &StaticFieldKey| arrays.get(f).or_else(|| computed.get(f));
    let is_array = |f: &StaticFieldKey| {
        arrays.contains_key(f) || (computed.contains_key(f) && f.2.starts_with('['))
    };
    // what the initialiser does to them outside other fields' initialisers
    let mut touched: BTreeSet<StaticFieldKey> = BTreeSet::new();
    for (b, block) in clinit.blocks.iter().enumerate() {
        for (s, stmt) in block.stmts.iter().enumerate() {
            if !in_units.contains(&(b, s)) {
                let refs = refs_of(stmt);
                touched.extend(refs.reads.into_iter().filter(|f| is_array(f)));
                touched.extend(refs.writes.into_iter().filter(|f| computed.contains_key(f)));
            }
        }
        touched.extend(
            terminator_reads(&block.terminator)
                .into_iter()
                .filter(|f| is_array(f)),
        );
    }
    if touched.is_empty() {
        return (fills, failed);
    }
    let Some(parts) = parts_of(clinit) else {
        let reason = "the code that sets it up cannot be cut out of the declaring class's \
                      initialiser";
        failed.extend(touched.into_iter().map(|f| (f, reason)));
        return (fills, failed);
    };
    let refs: Vec<PartRefs> = parts.iter().map(|p| part_refs(clinit, p)).collect();
    let live = live_between(clinit, &parts);
    let everywhere = holdings(refs.iter());

    // Parts go together when a value flows between them, when they use the same moving array,
    // or when they assign the same moving static.
    let mut parent: Vec<usize> = (0..parts.len()).collect();
    fn root(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    fn join(parent: &mut [usize], a: usize, b: usize) {
        let (a, b) = (root(parent, a), root(parent, b));
        parent[a.max(b)] = a.min(b);
    }
    let mut last_ref: HashMap<Var, usize> = HashMap::new();
    let mut last_use: HashMap<&StaticFieldKey, usize> = HashMap::new();
    for (i, part) in refs.iter().enumerate() {
        for var in &part.vars {
            if live[i].contains(var)
                && let Some(&j) = last_ref.get(var)
            {
                join(&mut parent, i, j);
            }
            last_ref.insert(*var, i);
        }
        let used = part.reads.iter().filter(|f| is_array(f));
        let assigned = part.writes.iter().filter(|f| computed.contains_key(*f));
        for field in used.chain(assigned) {
            if let Some(&j) = last_use.get(field) {
                join(&mut parent, i, j);
            }
            last_use.insert(field, i);
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..parts.len() {
        groups.entry(root(&mut parent, i)).or_default().push(i);
    }

    for members in groups.into_values() {
        let assigns: BTreeSet<StaticFieldKey> = members
            .iter()
            .flat_map(|&i| &refs[i].writes)
            .filter(|f| computed.contains_key(*f))
            .cloned()
            .collect();
        let fields: BTreeSet<StaticFieldKey> = members
            .iter()
            .flat_map(|&i| &refs[i].reads)
            .filter(|f| is_array(f))
            .cloned()
            .chain(assigns.iter().cloned())
            .collect();
        if fields.is_empty() {
            continue;
        }
        let inside: HashSet<usize> = members.iter().copied().collect();
        let mut reads = HashSet::new();
        for &i in &members {
            reads.extend(refs[i].reads.iter().cloned());
            for method in &refs[i].calls {
                reads.extend(calls.of(method).iter().cloned());
            }
        }
        reads.retain(|f| !fields.contains(f));
        let dsts: BTreeSet<&String> = fields.iter().filter_map(dst_of).collect();
        let own = holdings(members.iter().map(|&i| &refs[i]));
        // a static assigned here is read only once it has its value
        let last_assigned = |field: &StaticFieldKey| {
            members
                .iter()
                .rev()
                .find(|&&i| refs[i].writes.contains(field))
                .copied()
        };
        let read_early = assigns.iter().any(|field| {
            let last = last_assigned(field).expect("an assigned static has its assignment");
            (0..last).filter(|i| !inside.contains(i)).any(|i| {
                refs[i].reads.contains(field)
                    || refs[i].calls.iter().any(|m| calls.of(m).contains(field))
            })
        });
        let reason = if members
            .iter()
            .any(|&i| matches!(parts[i], Part::Stmt(b, s) if in_units.contains(&(b, s))))
        {
            Some("the code that sets it up shares values with another field's initialiser")
        } else if dsts.len() > 1 {
            Some("the code that sets it up also sets up statics that go to another class")
        } else if members
            .iter()
            .any(|&i| refs[i].writes.iter().any(|f| !assigns.contains(f)))
        {
            Some("the code that sets it up assigns other statics")
        } else if members.iter().any(|&i| {
            refs[i].monitors
                || refs[i]
                    .changes
                    .iter()
                    .any(|c| !hangs_off(c.as_ref(), &own).is_some_and(|s| s.is_subset(&fields)))
        }) {
            Some("the code that sets it up changes other arrays or objects")
        } else if members
            .iter()
            .flat_map(|&i| &refs[i].calls)
            .any(|m| !calls.writes_of(m).is_empty())
        {
            Some("the code that sets it up calls methods which assign statics")
        } else if read_early {
            Some("it is read before the code that sets it up has run")
        } else if !reads.is_empty()
            && (members[0]..parts.len())
                .filter(|i| !inside.contains(i))
                .any(|i| {
                    // it could no longer see the values it was made from
                    let refers = |f: &StaticFieldKey| f.2.starts_with(['[', 'L']);
                    !refs[i].writes.is_disjoint(&reads)
                        || refs[i]
                            .calls
                            .iter()
                            .any(|m| !calls.writes_of(m).is_disjoint(&reads))
                        || refs[i].changes.iter().any(|c| {
                            match hangs_off(c.as_ref(), &everywhere) {
                                Some(statics) => statics.iter().any(|f| reads.contains(f)),
                                None => reads.iter().any(refers),
                            }
                        })
                })
        {
            Some("the code that sets it up reads a static that changes afterwards")
        } else {
            None
        };
        if let Some(reason) = reason {
            failed.extend(fields.into_iter().map(|f| (f, reason)));
            continue;
        }
        fills.push(Fill {
            src: class.to_string(),
            dst: dsts.into_iter().next().expect("a fill has a field").clone(),
            fields: fields.into_iter().collect(),
            assigns: assigns.into_iter().collect(),
            parts: members.into_iter().map(|i| parts[i].clone()).collect(),
        });
    }
    (fills, failed)
}

// ---- ordering a destination ---------------------------------------------------------------

/// Statics that calling a method may read or assign, following static calls.
struct CallReads<'a> {
    methods: HashMap<MethodKey, &'a IrMethod>,
    internal: &'a BTreeSet<String>,
    hierarchy: &'a ClassHierarchy,
    memo: HashMap<MethodKey, (HashSet<StaticFieldKey>, HashSet<StaticFieldKey>)>,
}

impl CallReads<'_> {
    /// The statics it reads without also assigning them.
    fn of(&mut self, method: &MethodKey) -> &HashSet<StaticFieldKey> {
        &self.effects(method).0
    }

    fn writes_of(&mut self, method: &MethodKey) -> &HashSet<StaticFieldKey> {
        &self.effects(method).1
    }

    fn effects(
        &mut self,
        method: &MethodKey,
    ) -> &(HashSet<StaticFieldKey>, HashSet<StaticFieldKey>) {
        if !self.memo.contains_key(method) {
            let effects = self.collect_effects(method);
            self.memo.insert(method.clone(), effects);
        }
        &self.memo[method]
    }

    fn collect_effects(
        &self,
        method: &MethodKey,
    ) -> (HashSet<StaticFieldKey>, HashSet<StaticFieldKey>) {
        let mut reads = HashSet::new();
        let mut writes = HashSet::new();
        let mut seen = HashSet::new();
        let mut stack = vec![method.clone()];
        while let Some(mut key) = stack.pop() {
            while !self.methods.contains_key(&key) {
                match self.hierarchy.superclass(&key.0) {
                    Some(sup) => key.0 = sup.to_string(),
                    None => break,
                }
            }
            let Some(ir) = self.methods.get(&key) else {
                continue;
            };
            if !seen.insert(key) {
                continue;
            }
            let usage = collect_usage_method(ir, self.internal);
            reads.extend(
                usage
                    .static_fields
                    .into_keys()
                    .filter(|f| !usage.static_field_writes.contains(f)),
            );
            writes.extend(usage.static_field_writes);
            stack.extend(usage.static_calls.into_keys());
        }
        (reads, writes)
    }
}

struct Node {
    piece: Piece,
    refs: Refs,
    /// The arrays whose contents it fills.
    fills: Vec<StaticFieldKey>,
    /// Position in the original order of the jar, used to break ties.
    rank: (u8, usize, usize, usize),
}

fn path_exists(edges: &[BTreeSet<usize>], from: usize, to: usize) -> bool {
    let mut seen = vec![false; edges.len()];
    let mut stack = vec![from];
    while let Some(n) = stack.pop() {
        if n == to {
            return true;
        }
        if !std::mem::replace(&mut seen[n], true) {
            stack.extend(edges[n].iter().copied());
        }
    }
    false
}

/// Orders the nodes so that statics are assigned before they are read, and arrays filled before
/// anything else reads them. On failure returns the incoming fields that cannot be ordered.
fn order_nodes(
    nodes: &[Node],
    calls: &mut CallReads,
    fills: &[Fill],
) -> Result<Vec<Piece>, Vec<StaticFieldKey>> {
    let writer: HashMap<&StaticFieldKey, usize> = nodes
        .iter()
        .enumerate()
        .flat_map(|(i, n)| {
            n.refs
                .writes
                .iter()
                .chain(&n.refs.also_writes)
                .map(move |w| (w, i))
        })
        .collect();
    let filler: HashMap<&StaticFieldKey, usize> = nodes
        .iter()
        .enumerate()
        .flat_map(|(i, n)| n.fills.iter().map(move |f| (f, i)))
        .collect();
    // edges[a] holds the nodes that must run after a
    let mut edges = vec![BTreeSet::new(); nodes.len()];
    // the destination's own statements keep their order
    let own: Vec<usize> = (0..nodes.len())
        .filter(|&i| matches!(nodes[i].piece, Piece::Own(_)))
        .collect();
    for pair in own.windows(2) {
        edges[pair[0]].insert(pair[1]);
    }
    let is_own = |i: usize| matches!(nodes[i].piece, Piece::Own(_));
    for (reader, node) in nodes.iter().enumerate() {
        for field in &node.refs.reads {
            if let Some(&w) = writer.get(field)
                && w != reader
                && !(is_own(w) && is_own(reader))
            {
                edges[w].insert(reader);
            }
            if let Some(&f) = filler.get(field)
                && f != reader
                && writer.get(field) != Some(&reader)
            {
                edges[f].insert(reader);
            }
        }
    }
    // reads made by called methods are honoured as far as the direct reads allow
    for (reader, node) in nodes.iter().enumerate() {
        for method in &node.refs.calls {
            let mut indirect: Vec<usize> = calls
                .of(method)
                .iter()
                .flat_map(|f| [writer.get(f).copied(), filler.get(f).copied()])
                .flatten()
                .collect();
            indirect.sort_unstable();
            for w in indirect {
                if w != reader && !(is_own(w) && is_own(reader)) && !path_exists(&edges, reader, w)
                {
                    edges[w].insert(reader);
                }
            }
        }
    }

    let mut waiting = vec![0usize; nodes.len()];
    for targets in &edges {
        for &t in targets {
            waiting[t] += 1;
        }
    }
    let mut ready: BTreeSet<((u8, usize, usize, usize), usize)> = (0..nodes.len())
        .filter(|&i| waiting[i] == 0)
        .map(|i| (nodes[i].rank, i))
        .collect();
    let mut order = Vec::with_capacity(nodes.len());
    while let Some((_, i)) = ready.pop_first() {
        order.push(nodes[i].piece.clone());
        for &t in &edges[i] {
            waiting[t] -= 1;
            if waiting[t] == 0 {
                ready.insert((nodes[t].rank, t));
            }
        }
    }
    if order.len() == nodes.len() {
        return Ok(order);
    }
    Err((0..nodes.len())
        .filter(|&i| waiting[i] > 0)
        .flat_map(|i| match &nodes[i].piece {
            Piece::Incoming(field) => vec![field.clone()],
            Piece::Fill(fill) => fills[*fill].fields.clone(),
            Piece::Own(_) => Vec::new(),
        })
        .collect())
}

// ---- planning -----------------------------------------------------------------------------

/// Groups of classes whose initialisers would need each other.
fn class_cycles(graph: &BTreeMap<String, BTreeSet<String>>) -> Vec<BTreeSet<String>> {
    let reach = |from: &String| {
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut stack = vec![from.clone()];
        while let Some(c) = stack.pop() {
            for d in graph.get(&c).into_iter().flatten() {
                if seen.insert(d.clone()) {
                    stack.push(d.clone());
                }
            }
        }
        seen
    };
    let reachable: BTreeMap<&String, BTreeSet<String>> =
        graph.keys().map(|c| (c, reach(c))).collect();
    let mut done: BTreeSet<&String> = BTreeSet::new();
    let mut cycles = Vec::new();
    for (&class, targets) in &reachable {
        if done.contains(class) || !targets.contains(class) {
            continue;
        }
        let group: BTreeSet<String> = targets
            .iter()
            .filter(|t| reachable.get(t).is_some_and(|r| r.contains(class)))
            .cloned()
            .collect();
        done.extend(reachable.keys().filter(|k| group.contains(**k)));
        cycles.push(group);
    }
    cycles
}

/// Decides which of the `wanted` moves (`field -> destination class`) can be made, and how the
/// affected `<clinit>`s have to be ordered afterwards. `lifted` maps class names to methods.
pub(super) fn plan(
    lifted: &BTreeMap<String, (usize, &[IrMethod])>,
    wanted: &BTreeMap<StaticFieldKey, String>,
    async_methods: &BTreeSet<MethodKey>,
    internal: &BTreeSet<String>,
    hierarchy: &ClassHierarchy,
    whole: &BTreeMap<String, String>,
) -> LinkedInitPlan {
    let clinit_of = |class: &str| {
        lifted
            .get(class)
            .and_then(|(_, irs)| irs.iter().find(|m| m.method_name == "<clinit>"))
    };
    let is_async = |class: &str| {
        async_methods.contains(&(class.to_string(), "<clinit>".to_string(), "()V".to_string()))
    };

    // A whole `<clinit>` (`whole`: class -> where it goes) takes its fields with it when
    // `merge_clinit` will be able to put the destination's startup code in front of it.
    let travels_whole: BTreeSet<&String> = whole
        .iter()
        .filter(|(src, dst)| {
            !is_async(src)
                && !is_async(dst)
                && clinit_of(src).is_some_and(open_at_the_front)
                && clinit_of(dst).is_none_or(|c| c.blocks.len() == 1 && c.locals.is_empty())
        })
        .map(|(src, _)| src)
        .collect();

    let mut plan = LinkedInitPlan::default();
    for (field, dst) in wanted {
        if plan.shared_with.contains_key(field) {
            continue;
        }
        let found = match clinit_of(&field.0) {
            None => Ok(Found::Nothing),
            Some(_) if travels_whole.contains(&field.0) && whole.get(&field.0) == Some(dst) => {
                Ok(Found::Nothing)
            }
            Some(_) if is_async(&field.0) => Err("its class has an asynchronous initialiser"),
            Some(clinit) => find_unit(field, clinit, &|other| {
                wanted.get(other) == Some(dst) && !plan.units.contains_key(other)
            }),
        };
        match found {
            Ok(found) => {
                plan.movable.insert(field.clone());
                match found {
                    Found::Nothing => {}
                    Found::Redundant(block, stmt) => {
                        plan.redundant
                            .push((field.clone(), field.0.clone(), block, stmt));
                    }
                    Found::Unit(unit) => {
                        for other in &unit.also {
                            plan.blocked.remove(other);
                            plan.movable.insert(other.clone());
                            plan.shared_with.insert(other.clone(), field.clone());
                        }
                        plan.units.insert(field.clone(), unit);
                    }
                }
            }
            Err(reason) => {
                plan.blocked.insert(field.clone(), reason);
            }
        }
    }

    let mut calls = CallReads {
        methods: lifted
            .iter()
            .flat_map(|(class, (_, irs))| {
                irs.iter().map(move |ir| {
                    (
                        (class.clone(), ir.method_name.clone(), ir.descriptor.clone()),
                        ir,
                    )
                })
            })
            .collect(),
        internal,
        hierarchy,
        memo: HashMap::new(),
    };

    // Code left in an initialiser that fills a moving array goes with the array, and so does
    // the code that computes a moving static no single statement initialises.
    for (class, (_, irs)) in lifted {
        let Some(clinit) = irs.iter().find(|m| m.method_name == "<clinit>") else {
            continue;
        };
        if is_async(class) {
            continue;
        }
        let ours = |field: &StaticFieldKey, dst: &String| {
            &field.0 == class && !(travels_whole.contains(class) && whole.get(class) == Some(dst))
        };
        let arrays: BTreeMap<StaticFieldKey, String> = wanted
            .iter()
            .filter(|(field, dst)| {
                ours(field, dst) && field.2.starts_with('[') && plan.movable.contains(*field)
            })
            .map(|(field, dst)| (field.clone(), dst.clone()))
            .collect();
        let computed: BTreeMap<StaticFieldKey, String> = wanted
            .iter()
            .filter(|(field, dst)| ours(field, dst) && plan.blocked.contains_key(*field))
            .map(|(field, dst)| (field.clone(), dst.clone()))
            .collect();
        if arrays.is_empty() && computed.is_empty() {
            continue;
        }
        let in_units: HashSet<(usize, usize)> = plan
            .units
            .values()
            .filter(|unit| &unit.src == class)
            .flat_map(|unit| unit.stmts.iter().map(|&s| (unit.block, s)))
            .chain(
                plan.redundant
                    .iter()
                    .filter(|(_, src, ..)| src == class)
                    .map(|(_, _, block, stmt)| (*block, *stmt)),
            )
            .collect();
        let (found, failed) = find_fills(class, clinit, &arrays, &computed, &in_units, &mut calls);
        for (field, reason) in failed {
            // a computed static stays for this reason; an array when code left uses it
            if let Some(blocked) = plan.blocked.get_mut(&field) {
                *blocked = reason;
            } else {
                plan.fill_failures.insert(field, reason);
            }
        }
        for fill in found {
            for field in &fill.fields {
                plan.fill_of.insert(field.clone(), plan.fills.len());
                if plan.blocked.remove(field).is_some() {
                    plan.movable.insert(field.clone());
                }
            }
            plan.fills.push(fill);
        }
    }

    // Blocking one field changes where others' inputs live, so repeat until nothing changes.
    loop {
        let mut newly_blocked: Vec<(StaticFieldKey, &'static str)> = Vec::new();
        plan.schedules.clear();
        let active: Vec<bool> = plan
            .fills
            .iter()
            .map(|fill| fill.fields.iter().all(|f| plan.movable.contains(f)))
            .collect();

        // what leaves each initialiser: statements, and the terminators of control flow
        let mut leaving: HashMap<(&str, usize, usize), Leaving> = HashMap::new();
        for (field, unit) in &plan.units {
            if plan.movable.contains(field) {
                for &s in &unit.stmts {
                    leaving.insert((unit.src.as_str(), unit.block, s), Leaving::Unit(field));
                }
            }
        }
        let mut leaving_terms: HashMap<(&str, usize), usize> = HashMap::new();
        for (i, fill) in plan.fills.iter().enumerate().filter(|(i, _)| active[*i]) {
            let src = clinit_of(&fill.src).expect("a fill comes from a <clinit>");
            for part in &fill.parts {
                match part {
                    Part::Stmt(b, s) => {
                        leaving.insert((fill.src.as_str(), *b, *s), Leaving::Fill(i));
                    }
                    Part::Region { from, blocks, .. } => {
                        leaving_terms.insert((fill.src.as_str(), *from), i);
                        for &b in blocks {
                            leaving_terms.insert((fill.src.as_str(), b), i);
                            for s in 0..src.blocks[b].stmts.len() {
                                leaving.insert((fill.src.as_str(), b, s), Leaving::Fill(i));
                            }
                        }
                    }
                }
            }
        }

        // order every destination
        let mut incoming: BTreeMap<&String, (Vec<&StaticFieldKey>, Vec<usize>)> = BTreeMap::new();
        for field in wanted.keys() {
            if plan.movable.contains(field) && plan.units.contains_key(field) {
                incoming.entry(&wanted[field]).or_default().0.push(field);
            }
        }
        for (i, fill) in plan.fills.iter().enumerate().filter(|(i, _)| active[*i]) {
            incoming.entry(&fill.dst).or_default().1.push(i);
        }
        // what an incoming piece refers to
        let unit_refs = |field: &StaticFieldKey| -> Refs {
            let unit = &plan.units[field];
            let src = clinit_of(&unit.src).expect("a unit comes from a <clinit>");
            let mut refs = Refs::default();
            for &s in &unit.stmts {
                let r = refs_of(&src.blocks[unit.block].stmts[s]);
                refs.reads.extend(r.reads);
                refs.calls.extend(r.calls);
            }
            refs.writes = Some(field.clone());
            refs.also_writes = unit.also.clone();
            refs
        };
        let fill_refs = |i: usize| -> Refs {
            let fill = &plan.fills[i];
            let src = clinit_of(&fill.src).expect("a fill comes from a <clinit>");
            let mut refs = Refs::default();
            for part in &fill.parts {
                let r = part_refs(src, part);
                refs.reads.extend(r.reads);
                refs.calls.extend(r.calls);
            }
            refs.writes = fill.assigns.first().cloned();
            refs.also_writes = fill.assigns.iter().skip(1).cloned().collect();
            refs
        };
        for (dst, (fields, fills)) in &incoming {
            let clinit = clinit_of(dst);
            let straight = clinit.is_none_or(|c| c.blocks.len() == 1);
            if is_async(dst) {
                let reason = "the destination has an asynchronous initialiser";
                newly_blocked.extend(fields.iter().map(|f| ((*f).clone(), reason)));
                newly_blocked.extend(
                    fills
                        .iter()
                        .flat_map(|&i| &plan.fills[i].fields)
                        .map(|f| (f.clone(), reason)),
                );
                continue;
            }
            // moved handlers keep finding their exception in `$s0_r`, so it has one type there
            let mut catch_type = clinit.and_then(|c| c.stack_regs.get(&CATCH_REG));
            for &i in fills {
                let fill = &plan.fills[i];
                let src = clinit_of(&fill.src).expect("a fill comes from a <clinit>");
                let uses = fill
                    .parts
                    .iter()
                    .any(|p| part_refs(src, p).vars.contains(&Var::Stack(CATCH_REG)));
                let Some(ty) = src.stack_regs.get(&CATCH_REG).filter(|_| uses) else {
                    continue;
                };
                if catch_type.is_some_and(|other| other != ty) {
                    let reason = "its handlers' exception register has another type in the \
                                  destination";
                    newly_blocked.extend(fill.fields.iter().map(|f| (f.clone(), reason)));
                } else {
                    catch_type = Some(ty);
                }
            }
            let mut nodes = Vec::new();
            if let Some(clinit) = clinit {
                if straight {
                    for (s, stmt) in clinit.blocks[0].stmts.iter().enumerate() {
                        if !leaving.contains_key(&(dst.as_str(), 0, s)) {
                            nodes.push(Node {
                                piece: Piece::Own(s),
                                refs: refs_of(stmt),
                                fills: Vec::new(),
                                rank: (0, 0, 0, s),
                            });
                        }
                    }
                } else {
                    // incoming code goes in front of the loops, so it must not depend on them,
                    // through the methods it calls either
                    let assigned: HashSet<StaticFieldKey> = clinit
                        .blocks
                        .iter()
                        .flat_map(|b| &b.stmts)
                        .filter_map(|s| refs_of(s).writes)
                        .collect();
                    let entry_once = blocks_run_once(clinit).first() == Some(&true);
                    let mut depends = |refs: Refs| {
                        !entry_once
                            || !refs.reads.is_disjoint(&assigned)
                            || refs
                                .calls
                                .iter()
                                .any(|m| !calls.of(m).is_disjoint(&assigned))
                    };
                    let reason = "the destination's initialiser has loops it would depend on";
                    for field in fields {
                        if depends(unit_refs(field)) {
                            newly_blocked.push(((*field).clone(), reason));
                        }
                    }
                    for &i in fills {
                        if depends(fill_refs(i)) {
                            newly_blocked
                                .extend(plan.fills[i].fields.iter().map(|f| (f.clone(), reason)));
                        }
                    }
                }
            }
            for field in fields {
                let unit = &plan.units[*field];
                let last = *unit.stmts.last().expect("a unit has its PutStatic");
                nodes.push(Node {
                    piece: Piece::Incoming((*field).clone()),
                    refs: unit_refs(field),
                    fills: Vec::new(),
                    rank: (1, lifted[&unit.src].0, unit.block, last),
                });
            }
            for &i in fills {
                let fill = &plan.fills[i];
                let src = clinit_of(&fill.src).expect("a fill comes from a <clinit>");
                let (block, stmt) = match &fill.parts[0] {
                    Part::Stmt(b, s) => (*b, *s),
                    Part::Region { from, .. } => (*from, src.blocks[*from].stmts.len()),
                };
                nodes.push(Node {
                    piece: Piece::Fill(i),
                    refs: fill_refs(i),
                    fills: fill.fields.clone(),
                    rank: (1, lifted[&fill.src].0, block, stmt),
                });
            }
            match order_nodes(&nodes, &mut calls, &plan.fills) {
                Ok(order) => {
                    plan.schedules.insert((*dst).clone(), order);
                }
                Err(stuck) => newly_blocked.extend(
                    stuck
                        .into_iter()
                        .map(|f| (f, "its initialiser cannot be ordered in the destination")),
                ),
            }
        }

        // no two classes may come to need each other
        let home = |field: &StaticFieldKey| -> String {
            match wanted.get(field) {
                Some(dst) if plan.movable.contains(field) => dst.clone(),
                _ => field.0.clone(),
            }
        };
        let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        // edges that exist only because of a move, with the fields responsible
        let mut moved_edges: BTreeMap<(String, String), BTreeSet<StaticFieldKey>> = BTreeMap::new();
        let mut link = |from: &String, used: &StaticFieldKey, causes: &[StaticFieldKey]| {
            if !internal.contains(&used.0) {
                return;
            }
            let to = home(used);
            if &to == from {
                return;
            }
            graph.entry(from.clone()).or_default().insert(to.clone());
            let causes: Vec<StaticFieldKey> = causes
                .iter()
                .chain(Some(used).filter(|u| home(u) != u.0))
                .cloned()
                .collect();
            if !causes.is_empty() {
                moved_edges
                    .entry((from.clone(), to))
                    .or_default()
                    .extend(causes);
            }
        };
        for class in lifted.keys() {
            let Some(clinit) = clinit_of(class) else {
                continue;
            };
            // Hoisting can move an array allocation into its field declaration while leaving
            // the loop that fills it here. A getstatic or putstatic must still trigger that
            // loop on first use. Keep the array with any remaining code that uses it.
            let mut keep_array = |used: &StaticFieldKey| {
                if &used.0 == class
                    && used.2.starts_with('[')
                    && plan.movable.contains(used)
                    && !(travels_whole.contains(class) && whole.get(class) == wanted.get(used))
                {
                    let reason = plan.fill_failures.get(used).copied().unwrap_or(
                        "its array is used by code left in the declaring class's initialiser",
                    );
                    newly_blocked.push((used.clone(), reason));
                }
            };
            for (b, block) in clinit.blocks.iter().enumerate() {
                let reads = terminator_reads(&block.terminator);
                let (from, causes) = match leaving_terms.get(&(class.as_str(), b)) {
                    Some(&i) => (plan.fills[i].dst.clone(), plan.fills[i].fields.clone()),
                    None => {
                        reads.iter().for_each(&mut keep_array);
                        (class.clone(), Vec::new())
                    }
                };
                for used in &reads {
                    link(&from, used, &causes);
                }
                for (s, stmt) in block.stmts.iter().enumerate() {
                    let refs = refs_of(stmt);
                    let (from, causes) = match leaving.get(&(class.as_str(), b, s)) {
                        Some(Leaving::Unit(field)) => (home(field), vec![(*field).clone()]),
                        Some(Leaving::Fill(i)) => {
                            (plan.fills[*i].dst.clone(), plan.fills[*i].fields.clone())
                        }
                        None => {
                            refs.reads.iter().for_each(&mut keep_array);
                            (class.clone(), Vec::new())
                        }
                    };
                    for used in refs.reads.iter().chain(refs.writes.iter()) {
                        link(&from, used, &causes);
                    }
                }
            }
        }
        for cycle in class_cycles(&graph) {
            for ((from, to), fields) in &moved_edges {
                if cycle.contains(from) && cycle.contains(to) {
                    newly_blocked.extend(fields.iter().filter(|f| plan.movable.contains(*f)).map(
                        |f| {
                            (
                                f.clone(),
                                "moving it would make two initialisers need each other",
                            )
                        },
                    ));
                }
            }
        }

        if newly_blocked.is_empty() {
            return plan;
        }
        for (field, reason) in newly_blocked {
            // fields sharing a unit stand or fall together
            let first = plan.shared_with.get(&field).unwrap_or(&field).clone();
            let also = plan
                .units
                .get(&first)
                .map_or_else(Vec::new, |unit| unit.also.clone());
            for one in [first].into_iter().chain(also) {
                if plan.movable.remove(&one) {
                    plan.blocked.insert(one, reason);
                }
            }
            // and so do arrays filled by the same code
            if let Some(&i) = plan.fill_of.get(&field) {
                for one in plan.fills[i].fields.clone() {
                    if plan.movable.remove(&one) {
                        plan.blocked.insert(
                            one,
                            "its array is filled together with one that has to stay",
                        );
                    }
                }
            }
        }
    }
}

/// What leaves a statement's place: a field's initialiser, or a fill.
#[derive(Debug, Clone, Copy)]
enum Leaving<'a> {
    Unit(&'a StaticFieldKey),
    Fill(usize),
}

/// What is left of a `<clinit>` (typically loops filling tables), moved into another class: the
/// destination's own statements run first, then the moved code. `dst` must be straight-line,
/// because the moved code's control flow replaces its single block. A destination without any
/// startup code takes it as it is.
pub(super) fn merge_clinit(src: &IrMethod, dst: &IrMethod) -> Result<IrMethod, &'static str> {
    if dst.blocks.len() != 1 || !matches!(dst.blocks[0].terminator, IrTerminator::Return(None)) {
        return append_clinit(src, dst);
    }
    if dst.blocks[0].stmts.is_empty() {
        let mut merged = src.clone();
        merged.class_name = dst.class_name.clone();
        return Ok(merged);
    }
    if !open_at_the_front(src) {
        return Err("code cannot go in front of the initialiser's first block");
    }
    let temps = |method: &IrMethod| -> HashSet<u32> {
        method
            .blocks
            .iter()
            .flat_map(|block| &block.stmts)
            .flat_map(|stmt| refs_of(stmt).temps)
            .collect()
    };
    if !temps(src).is_disjoint(&temps(dst)) {
        return Err("both initialisers use the same temporary");
    }
    if !dst.locals.is_empty() {
        return Err("the destination's initialiser has local variables");
    }
    let mut merged = src.clone();
    merged.class_name = dst.class_name.clone();
    merged.blocks[0]
        .stmts
        .splice(0..0, dst.blocks[0].stmts.iter().cloned());
    Ok(merged)
}

/// The stack register a handler finds its exception in (`$s0_r`).
const CATCH_REG: StackReg = StackReg {
    slot: 0,
    bucket: lazarus_ir::TypeBucket::Ref,
};

/// How moving code's local variables and stack registers are renumbered.
#[derive(Debug, Clone, Copy)]
struct Slots {
    shift: u16,
    /// Leave [`CATCH_REG`] alone, so that moved handlers still find their exception.
    keep_catch_reg: bool,
}

impl Slots {
    fn local(self, local: &mut LocalVar) {
        local.slot += self.shift;
    }

    fn stack(self, reg: &mut StackReg) {
        if !(self.keep_catch_reg && *reg == CATCH_REG) {
            reg.slot += self.shift;
        }
    }
}

/// Renames the temporaries (through `temp`) and renumbers the local variables and stack
/// registers (by `slots`), in one statement.
fn rename_stmt(stmt: &mut IrStmt, temp: &mut dyn FnMut(u32) -> u32, slots: Slots) {
    match stmt {
        IrStmt::AssignLocal { dst, .. } => slots.local(dst),
        IrStmt::AssignTemp { id, .. } => *id = temp(*id),
        IrStmt::AssignStackReg { reg, .. } => slots.stack(reg),
        _ => {}
    }
    walk_stmt(stmt, &mut |e| rename_expr(e, temp, slots));
}

/// [`rename_stmt`] for a terminator.
fn rename_term(term: &mut IrTerminator, temp: &mut dyn FnMut(u32) -> u32, slots: Slots) {
    walk_term(term, &mut |e| rename_expr(e, temp, slots));
}

fn rename_expr(expr: &mut IrExpr, temp: &mut dyn FnMut(u32) -> u32, slots: Slots) {
    match expr {
        IrExpr::Temp(id, _) => *id = temp(*id),
        IrExpr::Local(local, _) => slots.local(local),
        IrExpr::StackReg(reg, _) => slots.stack(reg),
        IrExpr::PostIncLocal { var, .. } => slots.local(var),
        _ => {}
    }
}

/// Renumbers every temporary, local variable and stack register of `method` upwards.
fn shift_names(method: &mut IrMethod, temp_shift: u32, slot_shift: u16) {
    let mut temp = |id: u32| id + temp_shift;
    let slots = Slots {
        shift: slot_shift,
        keep_catch_reg: false,
    };
    for block in &mut method.blocks {
        for stmt in &mut block.stmts {
            rename_stmt(stmt, &mut temp, slots);
        }
        rename_term(&mut block.terminator, &mut temp, slots);
    }
    method.locals = std::mem::take(&mut method.locals)
        .into_iter()
        .map(|(mut local, ty)| {
            local.slot += slot_shift;
            (local, ty)
        })
        .collect();
    method.stack_regs = std::mem::take(&mut method.stack_regs)
        .into_iter()
        .map(|(mut reg, ty)| {
            reg.slot += slot_shift;
            (reg, ty)
        })
        .collect();
    method.slot_names = std::mem::take(&mut method.slot_names)
        .into_iter()
        .map(|(slot, name)| (slot + slot_shift, name))
        .collect();
    method.slot_origins = std::mem::take(&mut method.slot_origins)
        .into_iter()
        .map(|(a, b)| (a + slot_shift, b + slot_shift))
        .collect();
}

/// The moved code runs after a destination initialiser that has control flow of its own: every
/// way out of the destination's code leads on into the moved code's entry block. Nothing is
/// shared between the two bodies (temporaries, locals, stack registers), so no renaming is needed.
fn append_clinit(src: &IrMethod, dst: &IrMethod) -> Result<IrMethod, &'static str> {
    let Some(entry) = src.blocks.first() else {
        return Err("the moved initialiser has no code");
    };
    if !open_at_the_front(src) {
        return Err("the moved initialiser's first block is a loop or try entry");
    }
    let temps = |method: &IrMethod| -> HashSet<u32> {
        method
            .blocks
            .iter()
            .flat_map(|block| &block.stmts)
            .flat_map(|stmt| refs_of(stmt).temps)
            .collect()
    };
    // number the moved code's temporaries, locals and stack registers above the destination's
    let temp_shift = temps(dst).into_iter().max().map_or(0, |id| id + 1);
    let slot_shift = dst
        .locals
        .keys()
        .map(|l| l.slot)
        .chain(dst.stack_regs.keys().map(|r| r.slot))
        .chain(dst.slot_names.keys().copied())
        .chain(dst.slot_origins.iter().flat_map(|(a, b)| [*a, *b]))
        .max()
        .map_or(0, |slot| slot + 1);
    let mut src = src.clone();
    shift_names(&mut src, temp_shift, slot_shift);
    let src = &src;
    let offset = dst.blocks.iter().map(|b| b.id).max().map_or(0, |id| id + 1);
    let entry_id = entry.id + offset;
    let mut merged = dst.clone();
    let mut exits = 0;
    for block in &mut merged.blocks {
        if matches!(block.terminator, IrTerminator::Return(None)) {
            block.terminator = IrTerminator::Goto(entry_id);
            exits += 1;
        }
    }
    if exits == 0 {
        return Err("the destination's initialiser never finishes normally");
    }
    for block in &src.blocks {
        let mut block = block.clone();
        block.id += offset;
        match &mut block.terminator {
            IrTerminator::Goto(t) => *t += offset,
            IrTerminator::CondBranch {
                true_target,
                false_target,
                ..
            } => {
                *true_target += offset;
                *false_target += offset;
            }
            IrTerminator::Switch {
                cases,
                default_target,
                ..
            } => {
                *default_target += offset;
                for case in cases {
                    case.1 += offset;
                }
            }
            _ => {}
        }
        for edge in &mut block.exception_edges {
            edge.handler_block += offset;
        }
        merged.blocks.push(block);
    }
    merged.locals.extend(src.locals.clone());
    merged.stack_regs.extend(src.stack_regs.clone());
    merged.slot_names.extend(src.slot_names.clone());
    merged.slot_origins.extend(src.slot_origins.clone());
    Ok(merged)
}

/// The new `<clinit>` bodies, to be swapped in once every lifted class exists.
pub(super) struct Rewrite {
    /// `(source class, block, statement)` of every statement that leaves.
    removed: HashSet<(String, usize, usize)>,
    /// Source class -> control flow that leaves, by block id: `(from, to, blocks)`. The
    /// terminator of `from` becomes a jump to `to`, and `blocks` go.
    cuts: BTreeMap<String, Vec<(u32, u32, Vec<u32>)>>,
    /// Destination class -> what replaces its entry block's statements (straight-line
    /// destination) or goes in front of them.
    bodies: BTreeMap<String, (bool, Vec<Item>)>,
    /// Destination class -> the variables that arrive with control flow.
    arrivals: BTreeMap<String, Arrivals>,
}

/// An entry of a destination's new entry block.
#[derive(Debug, Clone)]
enum Item {
    Stmt(IrStmt),
    /// `entry` (a terminator) leads into `blocks`; every way out of them goes to `exit`. Block
    /// ids are the source's; they are renumbered where the control flow lands.
    Flow {
        entry: IrTerminator,
        blocks: Vec<IrBlock>,
        exit: u32,
    },
}

/// Local variables and stack registers that arrive in a `<clinit>`, already renumbered.
#[derive(Debug, Default)]
struct Arrivals {
    locals: BTreeMap<LocalVar, IrType>,
    stack_regs: BTreeMap<StackReg, IrType>,
    slot_names: BTreeMap<u16, String>,
    slot_origins: BTreeMap<u16, u16>,
}

/// The highest slot a method's variables use.
fn highest_slot(method: &IrMethod) -> Option<u16> {
    method
        .locals
        .keys()
        .map(|l| l.slot)
        .chain(method.stack_regs.keys().map(|r| r.slot))
        .chain(method.slot_names.keys().copied())
        .chain(method.slot_origins.iter().flat_map(|(a, b)| [*a, *b]))
        .chain(method.params.iter().map(|p| p.slot))
        .max()
}

impl LinkedInitPlan {
    /// Builds the new bodies. `clinit_of` returns the unmodified `<clinit>` of a class.
    pub(super) fn rewrite<'a>(&self, clinit_of: impl Fn(&str) -> Option<&'a IrMethod>) -> Rewrite {
        let active: Vec<&Fill> = self
            .fills
            .iter()
            .filter(|fill| fill.fields.iter().all(|f| self.movable.contains(f)))
            .collect();
        let removed: HashSet<(String, usize, usize)> = self
            .units
            .iter()
            .filter(|(field, _)| self.movable.contains(*field))
            .flat_map(|(_, u)| u.stmts.iter().map(|&s| (u.src.clone(), u.block, s)))
            .chain(
                self.redundant
                    .iter()
                    .filter(|(field, ..)| self.movable.contains(field))
                    .map(|(_, src, block, stmt)| (src.clone(), *block, *stmt)),
            )
            .chain(active.iter().flat_map(|fill| {
                fill.parts.iter().filter_map(|part| match part {
                    Part::Stmt(b, s) => Some((fill.src.clone(), *b, *s)),
                    Part::Region { .. } => None,
                })
            }))
            .collect();
        let mut cuts: BTreeMap<String, Vec<(u32, u32, Vec<u32>)>> = BTreeMap::new();
        for fill in &active {
            let src = clinit_of(&fill.src).expect("a fill comes from a <clinit>");
            for part in &fill.parts {
                if let Part::Region { from, to, blocks } = part {
                    cuts.entry(fill.src.clone()).or_default().push((
                        src.blocks[*from].id,
                        src.blocks[*to].id,
                        blocks.iter().map(|&b| src.blocks[b].id).collect(),
                    ));
                }
            }
        }

        // temporaries are numbered per method: give the arriving ones numbers nothing else uses
        let mut next_temp = self
            .units
            .values()
            .map(|unit| &unit.src)
            .chain(active.iter().map(|fill| &fill.src))
            .chain(self.schedules.keys())
            .filter_map(|class| clinit_of(class))
            .flat_map(|clinit| &clinit.blocks)
            .flat_map(|block| {
                let temps = block.stmts.iter().flat_map(|stmt| refs_of(stmt).temps);
                temps.chain(term_refs(&block.terminator).temps)
            })
            .max()
            .map_or(0, |highest| highest + 1);

        let mut bodies = BTreeMap::new();
        let mut arrivals: BTreeMap<String, Arrivals> = BTreeMap::new();
        for (dst, pieces) in &self.schedules {
            let own = clinit_of(dst);
            let straight = own.is_none_or(|c| c.blocks.len() == 1);
            // arriving variables go above every slot the destination uses
            let mut next_slot = own.and_then(highest_slot).map_or(0, |slot| slot + 1);
            let mut body = Vec::new();
            for piece in pieces {
                let mut renamed: HashMap<u32, u32> = HashMap::new();
                let mut fresh = |id: u32| {
                    *renamed.entry(id).or_insert_with(|| {
                        next_temp += 1;
                        next_temp - 1
                    })
                };
                match piece {
                    Piece::Own(s) => {
                        let own = own.expect("own statements come from a <clinit>");
                        body.push(Item::Stmt(own.blocks[0].stmts[*s].clone()));
                    }
                    Piece::Incoming(field) => {
                        let unit = &self.units[field];
                        let src = clinit_of(&unit.src).expect("a unit comes from a <clinit>");
                        let same = Slots {
                            shift: 0,
                            keep_catch_reg: true,
                        };
                        for &s in &unit.stmts {
                            let mut stmt = src.blocks[unit.block].stmts[s].clone();
                            rename_stmt(&mut stmt, &mut fresh, same);
                            body.push(Item::Stmt(stmt));
                        }
                    }
                    Piece::Fill(i) => {
                        let fill = &self.fills[*i];
                        let src = clinit_of(&fill.src).expect("a fill comes from a <clinit>");
                        let renumber = Slots {
                            shift: next_slot,
                            keep_catch_reg: true,
                        };
                        let vars: BTreeSet<Var> = fill
                            .parts
                            .iter()
                            .flat_map(|part| part_refs(src, part).vars)
                            .collect();
                        let into = arrivals.entry(dst.clone()).or_default();
                        let mut slots = BTreeSet::new();
                        for var in &vars {
                            match var {
                                Var::Local(local) => {
                                    let mut moved = *local;
                                    renumber.local(&mut moved);
                                    if let Some(ty) = src.locals.get(local) {
                                        into.locals.insert(moved, ty.clone());
                                    }
                                    slots.insert(local.slot);
                                }
                                Var::Stack(reg) => {
                                    let mut moved = *reg;
                                    renumber.stack(&mut moved);
                                    if let Some(ty) = src.stack_regs.get(reg) {
                                        into.stack_regs.insert(moved, ty.clone());
                                    }
                                    slots.insert(reg.slot);
                                }
                                Var::Temp(_) => {}
                            }
                        }
                        // names travel with their slots, and with the slots they were split from
                        let origins: Vec<u16> = slots
                            .iter()
                            .filter_map(|slot| src.slot_origins.get(slot).copied())
                            .collect();
                        slots.extend(origins);
                        let shift = renumber.shift;
                        for &slot in &slots {
                            if let Some(name) = src.slot_names.get(&slot) {
                                into.slot_names.insert(slot + shift, name.clone());
                            }
                            if let Some(&origin) = src.slot_origins.get(&slot) {
                                into.slot_origins.insert(slot + shift, origin + shift);
                            }
                        }
                        next_slot = shift + slots.last().map_or(0, |slot| slot + 1);
                        for part in &fill.parts {
                            match part {
                                Part::Stmt(b, s) => {
                                    let mut stmt = src.blocks[*b].stmts[*s].clone();
                                    rename_stmt(&mut stmt, &mut fresh, renumber);
                                    body.push(Item::Stmt(stmt));
                                }
                                Part::Region { from, to, blocks } => {
                                    let mut entry = src.blocks[*from].terminator.clone();
                                    rename_term(&mut entry, &mut fresh, renumber);
                                    let blocks = blocks
                                        .iter()
                                        .map(|&b| {
                                            let mut block = src.blocks[b].clone();
                                            for stmt in &mut block.stmts {
                                                rename_stmt(stmt, &mut fresh, renumber);
                                            }
                                            rename_term(
                                                &mut block.terminator,
                                                &mut fresh,
                                                renumber,
                                            );
                                            block
                                        })
                                        .collect();
                                    body.push(Item::Flow {
                                        entry,
                                        blocks,
                                        exit: src.blocks[*to].id,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            bodies.insert(dst.clone(), (straight, body));
        }
        Rewrite {
            removed,
            cuts,
            bodies,
            arrivals,
        }
    }
}

/// Sends every jump of `term` whose target `ids` renames to the new block.
fn retarget(term: &mut IrTerminator, ids: &HashMap<u32, u32>) {
    let new = |id: &mut u32| {
        if let Some(&to) = ids.get(id) {
            *id = to;
        }
    };
    match term {
        IrTerminator::Goto(target) => new(target),
        IrTerminator::CondBranch {
            true_target,
            false_target,
            ..
        } => {
            new(true_target);
            new(false_target);
        }
        IrTerminator::Switch {
            cases,
            default_target,
            ..
        } => {
            new(default_target);
            cases.iter_mut().for_each(|case| new(&mut case.1));
        }
        IrTerminator::Return(_) | IrTerminator::Throw(_) | IrTerminator::Unreachable => {}
    }
}

/// Joins block `id` with the block it jumps to, when nothing else enters that one: what is left
/// around code that has gone. Returns whether it did.
fn join_with_next(method: &mut IrMethod, id: u32) -> bool {
    let Some(at) = method.blocks.iter().position(|b| b.id == id) else {
        return false;
    };
    let IrTerminator::Goto(next) = method.blocks[at].terminator else {
        return false;
    };
    let entered_once = method
        .blocks
        .iter()
        .flat_map(|b| {
            let handlers = b.exception_edges.iter().map(|e| e.handler_block);
            b.terminator.successors().into_iter().chain(handlers)
        })
        .filter(|&t| t == next)
        .count()
        == 1;
    let Some(then) = method.blocks.iter().position(|b| b.id == next) else {
        return false;
    };
    let plain = |b: &IrBlock| b.exception_edges.is_empty() && !b.is_handler_entry;
    if !entered_once || then == 0 || !plain(&method.blocks[at]) || !plain(&method.blocks[then]) {
        return false;
    }
    let then = method.blocks.remove(then);
    let at = method
        .blocks
        .iter()
        .position(|b| b.id == id)
        .expect("the joined block is still there");
    method.blocks[at].stmts.extend(then.stmts);
    method.blocks[at].terminator = then.terminator;
    true
}

impl Rewrite {
    /// Classes that receive initialiser code (each needs a `<clinit>`).
    pub(super) fn destinations(&self) -> impl Iterator<Item = &String> {
        self.bodies.keys()
    }

    /// Applies the rewrite to the `<clinit>` of `class`.
    pub(super) fn apply(&self, class: &str, clinit: &mut IrMethod) {
        // a straight-line destination's new body already leaves out what moved away
        let replaced = self
            .bodies
            .get(class)
            .is_some_and(|(straight, _)| *straight);
        for (b, block) in clinit.blocks.iter_mut().enumerate() {
            let mut s = 0;
            block.stmts.retain(|_| {
                let keep = !self.removed.contains(&(class.to_string(), b, s));
                s += 1;
                keep
            });
        }
        let cuts = self.cuts.get(class).map_or(&[][..], Vec::as_slice);
        for (from, to, gone) in cuts {
            clinit.blocks.retain(|block| !gone.contains(&block.id));
            if let Some(block) = clinit.blocks.iter_mut().find(|block| block.id == *from) {
                block.terminator = IrTerminator::Goto(*to);
            }
        }
        // only once every cut is made: a block joined away may start the next one
        for (from, ..) in cuts {
            while join_with_next(clinit, *from) {}
        }
        if let Some((_, body)) = self.bodies.get(class)
            && !clinit.blocks.is_empty()
        {
            // the entry block splits wherever control flow arrives
            let entry = clinit.blocks[0].clone();
            let mut next_id = clinit
                .blocks
                .iter()
                .map(|b| b.id)
                .max()
                .map_or(0, |id| id + 1);
            let mut fresh = || {
                next_id += 1;
                next_id - 1
            };
            let mut built = Vec::new();
            let mut current = IrBlock {
                stmts: Vec::new(),
                terminator: IrTerminator::Unreachable,
                ..entry.clone()
            };
            for item in body {
                match item {
                    Item::Stmt(stmt) => current.stmts.push(stmt.clone()),
                    Item::Flow {
                        entry: into,
                        blocks,
                        exit,
                    } => {
                        let mut ids: HashMap<u32, u32> =
                            blocks.iter().map(|b| (b.id, fresh())).collect();
                        let after = fresh();
                        ids.insert(*exit, after);
                        current.terminator = into.clone();
                        retarget(&mut current.terminator, &ids);
                        built.push(std::mem::replace(
                            &mut current,
                            IrBlock {
                                id: after,
                                start_pc: entry.start_pc,
                                stmts: Vec::new(),
                                terminator: IrTerminator::Unreachable,
                                exception_edges: Vec::new(),
                                is_handler_entry: false,
                                handler_catch_type: None,
                            },
                        ));
                        for block in blocks {
                            let mut block = block.clone();
                            block.id = ids[&block.id];
                            retarget(&mut block.terminator, &ids);
                            for edge in &mut block.exception_edges {
                                edge.handler_block = ids[&edge.handler_block];
                            }
                            built.push(block);
                        }
                    }
                }
            }
            if !replaced {
                current.stmts.extend(entry.stmts.iter().cloned());
            }
            current.terminator = entry.terminator.clone();
            built.push(current);
            clinit.blocks.splice(0..1, built);
        }
        if let Some(arrivals) = self.arrivals.get(class) {
            clinit.locals.extend(arrivals.locals.clone());
            clinit.stack_regs.extend(arrivals.stack_regs.clone());
            clinit.slot_names.extend(arrivals.slot_names.clone());
            clinit.slot_origins.extend(arrivals.slot_origins.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::{MemberRef, ReturnType};
    use lazarus_ir::{ArrayElemType, IrBlock, IrType};

    fn key(owner: &str, name: &str) -> StaticFieldKey {
        (owner.into(), name.into(), "I".into())
    }

    fn member(owner: &str, name: &str) -> MemberRef {
        MemberRef {
            owner: owner.into(),
            name: name.into(),
            descriptor: "I".into(),
            is_interface: false,
        }
    }

    fn get(owner: &str, name: &str) -> IrExpr {
        IrExpr::GetStatic {
            field: member(owner, name),
            ty: IrType::Int,
        }
    }

    fn put(owner: &str, name: &str, value: IrExpr) -> IrStmt {
        IrStmt::PutStatic {
            field: member(owner, name),
            value,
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

    fn clinit(class: &str, blocks: Vec<IrBlock>) -> IrMethod {
        IrMethod {
            class_name: class.into(),
            method_name: "<clinit>".into(),
            descriptor: "()V".into(),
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

    fn straight(class: &str, stmts: Vec<IrStmt>) -> IrMethod {
        clinit(class, vec![block(0, stmts, IrTerminator::Return(None))])
    }

    /// Plans the moves and returns the resulting `<clinit>` of every class.
    fn run(
        classes: &[(&str, Vec<IrMethod>)],
        moves: &[(StaticFieldKey, &str)],
    ) -> (LinkedInitPlan, BTreeMap<String, IrMethod>) {
        let lifted: BTreeMap<String, (usize, &[IrMethod])> = classes
            .iter()
            .enumerate()
            .map(|(i, (name, irs))| (name.to_string(), (i, irs.as_slice())))
            .collect();
        let wanted: BTreeMap<StaticFieldKey, String> = moves
            .iter()
            .map(|(field, dst)| (field.clone(), dst.to_string()))
            .collect();
        let internal: BTreeSet<String> = classes.iter().map(|c| c.0.to_string()).collect();
        let hierarchy = ClassHierarchy::from_classes(&[]);
        let plan = plan(
            &lifted,
            &wanted,
            &BTreeSet::new(),
            &internal,
            &hierarchy,
            &BTreeMap::new(),
        );
        let find = |class: &str| {
            lifted
                .get(class)
                .and_then(|(_, irs)| irs.iter().find(|m| m.method_name == "<clinit>"))
        };
        let rewrite = plan.rewrite(find);
        let after = classes
            .iter()
            .map(|(name, _)| {
                let mut method = find(name)
                    .cloned()
                    .unwrap_or_else(|| straight(name, Vec::new()));
                rewrite.apply(name, &mut method);
                (name.to_string(), method)
            })
            .collect();
        (plan, after)
    }

    fn assigned(method: &IrMethod) -> Vec<String> {
        method
            .blocks
            .iter()
            .flat_map(|b| &b.stmts)
            .filter_map(|s| refs_of(s).writes.map(|w| w.1))
            .collect()
    }

    #[test]
    fn aliases_move_together_and_stay_in_order() {
        let source = straight(
            "src",
            vec![
                put("src", "english", IrExpr::IntConst(7)),
                put("src", "current", get("src", "english")),
                put("src", "kept", IrExpr::IntConst(1)),
            ],
        );
        let (plan, after) = run(
            &[("src", vec![source]), ("dst", vec![])],
            &[
                (key("src", "english"), "dst"),
                (key("src", "current"), "dst"),
            ],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert_eq!(assigned(&after["dst"]), ["english", "current"]);
        assert_eq!(assigned(&after["src"]), ["kept"]);
    }

    #[test]
    fn arriving_code_runs_before_the_destination_reads_it() {
        let source = straight("src", vec![put("src", "size", IrExpr::IntConst(50))]);
        let destination = straight("dst", vec![put("dst", "copy", get("src", "size"))]);
        let (plan, after) = run(
            &[("dst", vec![destination]), ("src", vec![source])],
            &[(key("src", "size"), "dst")],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert_eq!(assigned(&after["dst"]), ["size", "copy"]);
    }

    #[test]
    fn a_value_from_a_later_class_is_assigned_first() {
        // `a` comes first in the jar but is made from `b`, which a later class assigns
        let first = straight("a", vec![put("a", "table", get("b", "item"))]);
        let second = straight("b", vec![put("b", "item", IrExpr::IntConst(3))]);
        let (plan, after) = run(
            &[("a", vec![first]), ("b", vec![second]), ("dst", vec![])],
            &[(key("a", "table"), "dst"), (key("b", "item"), "dst")],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert_eq!(assigned(&after["dst"]), ["item", "table"]);
    }

    #[test]
    fn temporaries_move_with_their_assignment_and_are_renumbered() {
        // `$t0 = new int[1]; $t0[0] = 1; name = $t0;` in two classes that both use `$t0`
        let make = |class: &str, name: &str| {
            straight(
                class,
                vec![
                    IrStmt::AssignTemp {
                        id: 0,
                        ty: IrType::Int,
                        value: IrExpr::NewArray {
                            elem: ArrayElemType::Int,
                            length: Box::new(IrExpr::IntConst(1)),
                        },
                    },
                    IrStmt::ArrayStore {
                        elem: ArrayElemType::Int,
                        array: IrExpr::Temp(0, IrType::Int),
                        index: IrExpr::IntConst(0),
                        value: IrExpr::IntConst(1),
                    },
                    put(class, name, IrExpr::Temp(0, IrType::Int)),
                ],
            )
        };
        let (plan, after) = run(
            &[
                ("a", vec![make("a", "x")]),
                ("b", vec![make("b", "y")]),
                ("dst", vec![]),
            ],
            &[(key("a", "x"), "dst"), (key("b", "y"), "dst")],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        let stmts = &after["dst"].blocks[0].stmts;
        assert_eq!(stmts.len(), 6);
        let declared: HashSet<u32> = stmts
            .iter()
            .filter_map(|s| match s {
                IrStmt::AssignTemp { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        assert_eq!(declared.len(), 2, "two tables need two temporaries");
        for table in stmts.chunks(3) {
            assert_eq!(refs_of(&table[0]).temps, refs_of(&table[1]).temps);
            assert_eq!(refs_of(&table[0]).temps, refs_of(&table[2]).temps);
        }
        assert!(after["a"].blocks[0].stmts.is_empty());
    }

    #[test]
    fn a_field_read_before_its_assignment_stays() {
        let source = straight(
            "src",
            vec![
                put("src", "early", get("src", "late")),
                put("src", "late", IrExpr::IntConst(1)),
            ],
        );
        let (plan, after) = run(
            &[("src", vec![source]), ("dst", vec![])],
            &[(key("src", "late"), "dst")],
        );
        assert!(plan.blocked.contains_key(&key("src", "late")));
        assert_eq!(assigned(&after["src"]), ["early", "late"]);
    }

    #[test]
    fn a_static_assigned_in_a_loop_moves_with_the_loop() {
        // block 0 -> block 1 (loops on itself) -> block 2
        let source = clinit(
            "src",
            vec![
                block(0, Vec::new(), IrTerminator::Goto(1)),
                block(
                    1,
                    vec![put("src", "looped", IrExpr::IntConst(1))],
                    IrTerminator::CondBranch {
                        cond: IrCondition::IsNull {
                            is_null: true,
                            expr: IrExpr::Null,
                        },
                        true_target: 1,
                        false_target: 2,
                    },
                ),
                block(
                    2,
                    vec![put("src", "after", IrExpr::IntConst(2))],
                    IrTerminator::Return(None),
                ),
            ],
        );
        let (plan, after) = run(
            &[("src", vec![source]), ("dst", vec![])],
            &[(key("src", "looped"), "dst"), (key("src", "after"), "dst")],
        );
        // no single statement can carry `looped`, so its loop goes with it, in front of `after`
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert_whole(&after["dst"]);
        assert_eq!(assigned(&after["dst"]), ["looped", "after"]);
        assert!(assigned(&after["src"]).is_empty());
        // but not while code left behind reads it before the loop has run
        let early = clinit(
            "src",
            vec![
                block(
                    0,
                    vec![put("src", "early", get("src", "looped"))],
                    IrTerminator::Goto(1),
                ),
                block(
                    1,
                    vec![put("src", "looped", IrExpr::IntConst(1))],
                    IrTerminator::CondBranch {
                        cond: IrCondition::IsNull {
                            is_null: true,
                            expr: IrExpr::Null,
                        },
                        true_target: 1,
                        false_target: 2,
                    },
                ),
                block(2, Vec::new(), IrTerminator::Return(None)),
            ],
        );
        let (plan, after) = run(
            &[("src", vec![early]), ("dst", vec![])],
            &[(key("src", "looped"), "dst")],
        );
        assert_eq!(
            plan.blocked.get(&key("src", "looped")),
            Some(&"it is read before the code that sets it up has run")
        );
        assert_eq!(assigned(&after["src"]), ["early", "looped"]);
    }

    #[test]
    fn a_value_computed_in_a_try_moves_with_its_handler() {
        // `v = "Unknown"; try { v = probe(); } catch {} name = v; v = "x"; kept = v;`
        let v = || IrExpr::Local(counter(0), IrType::Ref("java/lang/String".into()));
        let probe = IrExpr::Invoke {
            kind: lazarus_ir::InvokeKind::Static,
            method: MemberRef {
                owner: "java/lang/System".into(),
                name: "getProperty".into(),
                descriptor: "()Ljava/lang/String;".into(),
                is_interface: false,
            },
            receiver: None,
            args: Vec::new(),
            ret_ty: IrType::Ref("java/lang/String".into()),
        };
        let assign = |value| IrStmt::AssignLocal {
            dst: counter(0),
            value,
        };
        let mut covered = block(1, vec![assign(probe)], IrTerminator::Goto(3));
        covered
            .exception_edges
            .push(lazarus_ir::BlockExceptionEdge {
                catch_type: None,
                handler_block: 2,
            });
        let mut handler = block(2, Vec::new(), IrTerminator::Goto(3));
        handler.is_handler_entry = true;
        let source = with_counters(
            clinit(
                "src",
                vec![
                    block(
                        0,
                        vec![assign(IrExpr::StringConst("Unknown".into()))],
                        IrTerminator::Goto(1),
                    ),
                    covered,
                    handler,
                    block(
                        3,
                        vec![
                            put("src", "name", v()),
                            assign(IrExpr::StringConst("x".into())),
                            put("src", "kept", v()),
                        ],
                        IrTerminator::Return(None),
                    ),
                ],
            ),
            &[0],
        );
        let (plan, after) = run(
            &[("src", vec![source]), ("dst", vec![])],
            &[(key("src", "name"), "dst")],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        let (src, dst) = (&after["src"], &after["dst"]);
        assert_whole(dst);
        assert_eq!(assigned(dst), ["name"]);
        let handlers: Vec<&IrBlock> = dst.blocks.iter().filter(|b| b.is_handler_entry).collect();
        assert_eq!(handlers.len(), 1);
        let covering = dst
            .blocks
            .iter()
            .find(|b| !b.exception_edges.is_empty())
            .expect("the try moves too");
        assert_eq!(covering.exception_edges[0].handler_block, handlers[0].id);
        // what is left: the second value, which reuses the variable
        assert_eq!(src.blocks.len(), 1);
        assert_eq!(assigned(src), ["kept"]);
    }

    #[test]
    fn a_table_filled_through_a_variable_moves() {
        // `t = table; table[1] = 2; t[0] = table[1];`
        let t = || IrExpr::Local(counter(0), IrType::Array(Box::new(ArrayElemType::Int)));
        let store = |array, index| IrStmt::ArrayStore {
            elem: ArrayElemType::Int,
            array,
            index: IrExpr::IntConst(index),
            value: IrExpr::ArrayLoad {
                elem: ArrayElemType::Int,
                array: Box::new(get_array("src", "table")),
                index: Box::new(IrExpr::IntConst(1)),
            },
        };
        let source = |value: IrExpr| {
            let mut method = straight(
                "src",
                vec![
                    IrStmt::AssignLocal {
                        dst: counter(0),
                        value,
                    },
                    store(get_array("src", "table"), 1),
                    store(t(), 0),
                ],
            );
            method
                .locals
                .insert(counter(0), IrType::Array(Box::new(ArrayElemType::Int)));
            method
        };
        let moves = [(array("src", "table"), "dst")];
        let (plan, after) = run(
            &[
                ("src", vec![source(get_array("src", "table"))]),
                ("dst", vec![]),
            ],
            &moves,
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert_whole(&after["dst"]);
        assert!(after["src"].blocks[0].stmts.is_empty());
        // the same, with the variable holding another table: that one would change too
        let (plan, _) = run(
            &[
                ("src", vec![source(get_array("src", "other"))]),
                ("dst", vec![]),
            ],
            &moves,
        );
        assert_eq!(
            plan.blocked.get(&array("src", "table")),
            Some(&"the code that sets it up changes other arrays or objects")
        );
    }

    #[test]
    fn two_names_for_one_object_move_as_one() {
        // `$t0 = 5; a = $t0; b = $t0;`
        let source = || {
            straight(
                "src",
                vec![
                    IrStmt::AssignTemp {
                        id: 0,
                        ty: IrType::Int,
                        value: IrExpr::IntConst(5),
                    },
                    put("src", "a", IrExpr::Temp(0, IrType::Int)),
                    put("src", "b", IrExpr::Temp(0, IrType::Int)),
                ],
            )
        };
        let (plan, after) = run(
            &[("src", vec![source()]), ("dst", vec![])],
            &[(key("src", "a"), "dst"), (key("src", "b"), "dst")],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert_eq!(assigned(&after["dst"]), ["a", "b"]);
        assert!(after["src"].blocks[0].stmts.is_empty());
        // sent to different classes, neither can leave
        let (plan, after) = run(
            &[("src", vec![source()]), ("dst", vec![]), ("other", vec![])],
            &[(key("src", "a"), "dst"), (key("src", "b"), "other")],
        );
        assert_eq!(plan.blocked.len(), 2, "{:?}", plan.blocked);
        assert_eq!(assigned(&after["src"]), ["a", "b"]);
    }

    #[test]
    fn code_follows_a_destination_that_has_control_flow() {
        let branch = IrTerminator::CondBranch {
            cond: IrCondition::IsNull {
                is_null: true,
                expr: IrExpr::Null,
            },
            true_target: 1,
            false_target: 2,
        };
        let destination = clinit(
            "dst",
            vec![
                block(0, vec![put("dst", "own", IrExpr::IntConst(1))], branch),
                block(
                    1,
                    vec![put("dst", "left", IrExpr::IntConst(2))],
                    IrTerminator::Goto(3),
                ),
                block(
                    2,
                    vec![put("dst", "right", IrExpr::IntConst(3))],
                    IrTerminator::Goto(3),
                ),
                block(3, Vec::new(), IrTerminator::Return(None)),
            ],
        );
        let source = clinit(
            "src",
            vec![
                block(
                    0,
                    vec![put("src", "first", IrExpr::IntConst(4))],
                    IrTerminator::Goto(1),
                ),
                block(1, Vec::new(), IrTerminator::Return(None)),
            ],
        );
        let merged = merge_clinit(&source, &destination).expect("it can follow");
        assert_eq!(assigned(&merged), ["own", "left", "right", "first"]);
        assert_eq!(merged.class_name, "dst");
        // the destination's way out leads into the moved code, whose own jump was renumbered
        assert!(matches!(merged.blocks[3].terminator, IrTerminator::Goto(4)));
        assert!(matches!(merged.blocks[4].terminator, IrTerminator::Goto(5)));
        assert!(matches!(
            merged.blocks[5].terminator,
            IrTerminator::Return(None)
        ));
    }

    #[test]
    fn a_whole_initialiser_takes_code_in_front_only_if_its_entry_is_open() {
        let destination = straight("dst", vec![put("dst", "own", IrExpr::IntConst(1))]);
        let source = |back_to: u32| {
            clinit(
                "src",
                vec![
                    block(
                        0,
                        vec![put("src", "first", IrExpr::IntConst(2))],
                        IrTerminator::Goto(1),
                    ),
                    block(
                        1,
                        vec![put("src", "second", IrExpr::IntConst(3))],
                        IrTerminator::CondBranch {
                            cond: IrCondition::IsNull {
                                is_null: true,
                                expr: IrExpr::Null,
                            },
                            true_target: back_to,
                            false_target: 2,
                        },
                    ),
                    block(2, Vec::new(), IrTerminator::Return(None)),
                ],
            )
        };
        let merged = merge_clinit(&source(1), &destination).expect("only block 1 repeats");
        assert_eq!(assigned(&merged), ["own", "first", "second"]);
        assert_eq!(merged.class_name, "dst");
        assert!(merge_clinit(&source(0), &destination).is_err());
    }

    #[test]
    fn classes_are_never_made_to_need_each_other() {
        // `dst` already needs `src`; moving `copy` would make `src` need `dst` as well
        let source = straight(
            "src",
            vec![
                put("src", "base", IrExpr::IntConst(1)),
                put("src", "copy", IrExpr::IntConst(2)),
                put("src", "user", get("src", "copy")),
            ],
        );
        let destination = straight("dst", vec![put("dst", "own", get("src", "base"))]);
        let (plan, after) = run(
            &[("src", vec![source]), ("dst", vec![destination])],
            &[(key("src", "copy"), "dst")],
        );
        assert!(plan.blocked.contains_key(&key("src", "copy")));
        assert_eq!(assigned(&after["dst"]), ["own"]);
        assert_eq!(assigned(&after["src"]), ["base", "copy", "user"]);
    }

    // ---- fills

    fn array(owner: &str, name: &str) -> StaticFieldKey {
        (owner.into(), name.into(), "[I".into())
    }

    fn get_array(owner: &str, name: &str) -> IrExpr {
        IrExpr::GetStatic {
            field: MemberRef {
                owner: owner.into(),
                name: name.into(),
                descriptor: "[I".into(),
                is_interface: false,
            },
            ty: IrType::Array(Box::new(ArrayElemType::Int)),
        }
    }

    fn counter(slot: u16) -> LocalVar {
        LocalVar {
            slot,
            bucket: lazarus_ir::TypeBucket::Int,
        }
    }

    /// `i = 0; while (i < 4) { owner.name[i] = value; i++; }` in blocks `first..first + 3`,
    /// leaving to `first + 3`, with the counter in `slot`. Block `first` runs once.
    fn fill_loop(owner: &str, name: &str, value: IrExpr, first: u32, slot: u16) -> Vec<IrBlock> {
        let i = || IrExpr::Local(counter(slot), IrType::Int);
        vec![
            block(
                first,
                vec![IrStmt::AssignLocal {
                    dst: counter(slot),
                    value: IrExpr::IntConst(0),
                }],
                IrTerminator::Goto(first + 1),
            ),
            block(
                first + 1,
                Vec::new(),
                IrTerminator::CondBranch {
                    cond: IrCondition::IntCmp {
                        op: lazarus_ir::CmpOp::Lt,
                        lhs: i(),
                        rhs: IrExpr::IntConst(4),
                    },
                    true_target: first + 2,
                    false_target: first + 3,
                },
            ),
            block(
                first + 2,
                vec![
                    IrStmt::ArrayStore {
                        elem: ArrayElemType::Int,
                        array: get_array(owner, name),
                        index: i(),
                        value,
                    },
                    IrStmt::AssignLocal {
                        dst: counter(slot),
                        value: IrExpr::BinOp {
                            op: lazarus_ir::BinOp::IAdd,
                            lhs: Box::new(i()),
                            rhs: Box::new(IrExpr::IntConst(1)),
                            ty: IrType::Int,
                        },
                    },
                ],
                IrTerminator::Goto(first + 1),
            ),
        ]
    }

    fn with_counters(mut method: IrMethod, slots: &[u16]) -> IrMethod {
        for &slot in slots {
            method.locals.insert(counter(slot), IrType::Int);
        }
        method
    }

    /// Every jump lands on a block of the method, and every variable it uses is declared.
    fn assert_whole(method: &IrMethod) {
        let ids: HashSet<u32> = method.blocks.iter().map(|b| b.id).collect();
        assert_eq!(ids.len(), method.blocks.len(), "block ids are unique");
        for block in &method.blocks {
            for target in block.terminator.successors() {
                assert!(
                    ids.contains(&target),
                    "{} jumps to missing {target}",
                    block.id
                );
            }
            let vars = block
                .stmts
                .iter()
                .flat_map(|s| stmt_vars(s).all())
                .chain(term_vars(&block.terminator).all());
            for var in vars {
                if let Var::Local(local) = var {
                    assert!(method.locals.contains_key(&local), "{local:?} is declared");
                }
            }
        }
    }

    /// The arrays the method stores into, in block order.
    fn filled(method: &IrMethod) -> Vec<String> {
        method
            .blocks
            .iter()
            .flat_map(|b| &b.stmts)
            .filter_map(|s| match s {
                IrStmt::ArrayStore { array, .. } => match root_of(array) {
                    Some(Root::Static(f)) => Some(f.1),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_loop_filling_an_array_moves_with_it() {
        // the allocation was hoisted into the field's declaration; the loop is left
        let mut blocks = fill_loop("src", "table", IrExpr::IntConst(7), 0, 0);
        blocks.push(block(
            3,
            vec![put("src", "kept", IrExpr::IntConst(1))],
            IrTerminator::Return(None),
        ));
        let source = with_counters(clinit("src", blocks), &[0]);
        let destination = with_counters(
            straight(
                "dst",
                vec![IrStmt::AssignLocal {
                    dst: counter(0),
                    value: IrExpr::IntConst(3),
                }],
            ),
            &[0],
        );
        let (plan, after) = run(
            &[("src", vec![source]), ("dst", vec![destination])],
            &[(array("src", "table"), "dst")],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert!(plan.movable.contains(&array("src", "table")));
        // what is left joins up into one block
        let src = &after["src"];
        assert_eq!(src.blocks.len(), 1);
        assert_eq!(assigned(src), ["kept"]);
        assert!(filled(src).is_empty());
        // the loop runs after the destination's own code, on a counter of its own
        let dst = &after["dst"];
        assert_whole(dst);
        assert_eq!(filled(dst), ["table"]);
        assert_eq!(dst.blocks.len(), 4);
        let entry = &dst.blocks[0].stmts;
        assert!(matches!(entry[0], IrStmt::AssignLocal { dst, .. } if dst == counter(0)));
        assert!(matches!(entry[1], IrStmt::AssignLocal { dst, .. } if dst == counter(1)));
        assert!(matches!(
            dst.blocks[3].terminator,
            IrTerminator::Return(None)
        ));
    }

    #[test]
    fn loops_sharing_a_counter_slot_go_their_own_ways() {
        // two tables in one initialiser, each loop counting in slot 0, bound for two classes
        let mut blocks = fill_loop("src", "crc32", IrExpr::IntConst(1), 0, 0);
        blocks.extend(fill_loop("src", "crc64", IrExpr::IntConst(2), 3, 0));
        blocks.push(block(6, Vec::new(), IrTerminator::Return(None)));
        let source = with_counters(clinit("src", blocks), &[0]);
        let (plan, after) = run(
            &[("src", vec![source]), ("crc", vec![]), ("model", vec![])],
            &[
                (array("src", "crc32"), "crc"),
                (array("src", "crc64"), "model"),
            ],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert_eq!(after["src"].blocks.len(), 1);
        assert!(after["src"].blocks[0].stmts.is_empty());
        for (class, table) in [("crc", "crc32"), ("model", "crc64")] {
            assert_whole(&after[class]);
            assert_eq!(filled(&after[class]), [table]);
        }
    }

    #[test]
    fn a_fill_that_reads_a_static_assigned_afterwards_stays() {
        let mut blocks = fill_loop("src", "table", get("src", "size"), 0, 0);
        blocks.push(block(
            3,
            vec![put("src", "size", IrExpr::IntConst(5))],
            IrTerminator::Return(None),
        ));
        let source = with_counters(clinit("src", blocks), &[0]);
        let (plan, after) = run(
            &[("src", vec![source.clone()]), ("dst", vec![])],
            &[(array("src", "table"), "dst")],
        );
        assert_eq!(
            plan.blocked.get(&array("src", "table")),
            Some(&"the code that sets it up reads a static that changes afterwards")
        );
        assert_eq!(after["src"], source);
    }

    #[test]
    fn a_fill_incrementing_an_unrelated_field_stays() {
        let counter = IrExpr::GetStatic {
            field: MemberRef {
                descriptor: "LCounter;".into(),
                ..member("src", "counter")
            },
            ty: IrType::Ref("Counter".into()),
        };
        for value in [
            IrExpr::PostIncStatic {
                field: member("src", "n"),
                delta: 1,
            },
            IrExpr::PostIncField {
                receiver: Box::new(counter),
                field: member("Counter", "n"),
                delta: 1,
            },
        ] {
            let mut blocks = fill_loop("src", "table", value, 0, 0);
            blocks.push(block(3, Vec::new(), IrTerminator::Return(None)));
            let source = with_counters(clinit("src", blocks), &[0]);
            let (plan, after) = run(
                &[("src", vec![source.clone()]), ("dst", vec![])],
                &[(array("src", "table"), "dst")],
            );
            assert!(plan.blocked.contains_key(&array("src", "table")));
            assert_eq!(after["src"], source);
        }
    }

    #[test]
    fn a_fill_checks_what_later_calls_write_transitively() {
        let call = |name: &str| {
            IrStmt::Expr(IrExpr::Invoke {
                kind: lazarus_ir::InvokeKind::Static,
                method: MemberRef {
                    descriptor: "()V".into(),
                    ..member("src", name)
                },
                receiver: None,
                args: Vec::new(),
                ret_ty: IrType::Void,
            })
        };
        let mut wrapper = straight("src", vec![call("setN")]);
        wrapper.method_name = "after".into();
        let mut setter = straight("src", vec![put("src", "n", IrExpr::IntConst(7))]);
        setter.method_name = "setN".into();
        for input in ["n", "unrelated"] {
            let mut blocks = fill_loop("src", "table", get("src", input), 0, 0);
            blocks.push(block(3, vec![call("after")], IrTerminator::Return(None)));
            let source = with_counters(clinit("src", blocks), &[0]);
            let (plan, after) = run(
                &[
                    ("src", vec![source.clone(), wrapper.clone(), setter.clone()]),
                    ("dst", vec![]),
                ],
                &[(array("src", "table"), "dst")],
            );
            if input == "n" {
                assert_eq!(
                    plan.blocked.get(&array("src", "table")),
                    Some(&"the code that sets it up reads a static that changes afterwards")
                );
                assert_eq!(after["src"], source);
            } else {
                assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
                assert_eq!(filled(&after["dst"]), ["table"]);
            }
        }
    }

    #[test]
    fn code_reading_a_filled_array_waits_for_the_fill() {
        let source = with_counters(
            clinit("src", {
                let mut blocks = fill_loop("src", "table", IrExpr::IntConst(7), 0, 0);
                blocks.push(block(3, Vec::new(), IrTerminator::Return(None)));
                blocks
            }),
            &[0],
        );
        // the destination reads the table as its first statement
        let first = IrExpr::ArrayLoad {
            elem: ArrayElemType::Int,
            array: Box::new(get_array("src", "table")),
            index: Box::new(IrExpr::IntConst(0)),
        };
        let destination = straight("dst", vec![put("dst", "first", first)]);
        let (plan, after) = run(
            &[("dst", vec![destination]), ("src", vec![source])],
            &[(array("src", "table"), "dst")],
        );
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        let dst = &after["dst"];
        assert_whole(dst);
        assert!(assigned(&clinit("dst", dst.blocks[..1].to_vec())).is_empty());
        assert_eq!(
            dst.blocks
                .last()
                .map(|b| assigned(&clinit("dst", vec![b.clone()]))),
            Some(vec!["first".to_string()])
        );
    }

    #[test]
    fn arrays_filled_by_one_loop_for_two_classes_stay() {
        // `sine[i] = ...; cosine[i] = ...` in one loop, the two tables bound for two classes
        let mut blocks = fill_loop("src", "sine", IrExpr::IntConst(1), 0, 0);
        if let IrStmt::ArrayStore { index, .. } = blocks[2].stmts[0].clone() {
            blocks[2].stmts.insert(
                1,
                IrStmt::ArrayStore {
                    elem: ArrayElemType::Int,
                    array: get_array("src", "cosine"),
                    index,
                    value: IrExpr::IntConst(2),
                },
            );
        }
        blocks.push(block(3, Vec::new(), IrTerminator::Return(None)));
        let source = with_counters(clinit("src", blocks), &[0]);
        let moves = |cosine_to: &'static str| {
            vec![
                (array("src", "sine"), "matrix"),
                (array("src", "cosine"), cosine_to),
            ]
        };
        let classes = [("src", vec![source]), ("matrix", vec![]), ("other", vec![])];
        let (plan, after) = run(&classes, &moves("other"));
        assert_eq!(plan.blocked.len(), 2, "{:?}", plan.blocked);
        assert_eq!(filled(&after["src"]), ["sine", "cosine"]);
        // to the same class they go together
        let (plan, after) = run(&classes, &moves("matrix"));
        assert!(plan.blocked.is_empty(), "{:?}", plan.blocked);
        assert_eq!(filled(&after["matrix"]), ["sine", "cosine"]);
    }
}
