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
    ClassHierarchy, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, MethodKey, StaticFieldKey,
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
}

/// An entry of a destination's schedule.
#[derive(Debug, Clone)]
enum Piece {
    /// Statement of the destination's own entry block.
    Own(usize),
    /// A unit coming from another class.
    Incoming(StaticFieldKey),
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
    /// Only set for the references of a whole unit with more than one assignment.
    also_writes: Vec<StaticFieldKey>,
    calls: Vec<MethodKey>,
    temps: HashSet<u32>,
    /// Uses locals, stack registers or a static increment, so it cannot leave its method.
    pinned: bool,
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
    let mut copy = stmt.clone();
    walk_stmt(&mut copy, &mut |e| match e {
        IrExpr::GetStatic { field, .. } => {
            refs.reads.insert(key_of(field));
        }
        IrExpr::PostIncStatic { field, .. } => {
            refs.reads.insert(key_of(field));
            refs.pinned = true;
        }
        IrExpr::Invoke { method, .. } => refs.calls.push((
            method.owner.clone(),
            method.name.clone(),
            method.descriptor.clone(),
        )),
        IrExpr::Temp(id, _) => {
            refs.temps.insert(*id);
        }
        IrExpr::Local(..) | IrExpr::StackReg(..) | IrExpr::PostIncLocal { .. } => {
            refs.pinned = true;
        }
        _ => {}
    });
    refs
}

fn terminator_reads(term: &IrTerminator) -> HashSet<StaticFieldKey> {
    let mut reads = HashSet::new();
    let mut term = term.clone();
    let mut note = |e: &mut IrExpr| {
        if let IrExpr::GetStatic { field, .. } | IrExpr::PostIncStatic { field, .. } = e {
            reads.insert(key_of(field));
        }
    };
    match &mut term {
        IrTerminator::CondBranch { cond, .. } => walk_cond(cond, &mut note),
        IrTerminator::Switch { expr, .. }
        | IrTerminator::Return(Some(expr))
        | IrTerminator::Throw(expr) => walk_expr(expr, &mut note),
        _ => {}
    }
    reads
}

/// Blocks that run exactly once whenever the method returns normally.
fn blocks_run_once(method: &IrMethod) -> Vec<bool> {
    let n = method.blocks.len();
    if method.blocks.iter().any(|b| !b.exception_edges.is_empty()) {
        return vec![false; n];
    }
    let index: HashMap<u32, usize> = method
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id, i))
        .collect();
    let successors: Vec<Vec<usize>> = method
        .blocks
        .iter()
        .map(|b| {
            let ids: Vec<u32> = match &b.terminator {
                IrTerminator::Goto(t) => vec![*t],
                IrTerminator::CondBranch {
                    true_target,
                    false_target,
                    ..
                } => vec![*true_target, *false_target],
                IrTerminator::Switch {
                    cases,
                    default_target,
                    ..
                } => cases.iter().map(|c| c.1).chain([*default_target]).collect(),
                _ => Vec::new(),
            };
            ids.iter().filter_map(|id| index.get(id).copied()).collect()
        })
        .collect();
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

// ---- ordering a destination ---------------------------------------------------------------

/// Statics that calling a method may read, following static and special calls.
struct CallReads<'a> {
    methods: HashMap<MethodKey, &'a IrMethod>,
    internal: &'a BTreeSet<String>,
    hierarchy: &'a ClassHierarchy,
    memo: HashMap<MethodKey, HashSet<StaticFieldKey>>,
}

impl CallReads<'_> {
    fn of(&mut self, method: &MethodKey) -> HashSet<StaticFieldKey> {
        if let Some(hit) = self.memo.get(method) {
            return hit.clone();
        }
        let mut reads = HashSet::new();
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
            stack.extend(usage.static_calls.into_keys());
        }
        self.memo.insert(method.clone(), reads.clone());
        reads
    }
}

struct Node {
    piece: Piece,
    refs: Refs,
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

/// Orders the nodes so that statics are assigned before they are read. On failure returns the
/// incoming fields that cannot be ordered.
fn order_nodes(nodes: &[Node], calls: &mut CallReads) -> Result<Vec<Piece>, Vec<StaticFieldKey>> {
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
        }
    }
    // reads made by called methods are honoured as far as the direct reads allow
    for (reader, node) in nodes.iter().enumerate() {
        for method in &node.refs.calls {
            let mut indirect: Vec<usize> = calls
                .of(method)
                .iter()
                .filter_map(|f| writer.get(f).copied())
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
        .filter_map(|i| match &nodes[i].piece {
            Piece::Incoming(field) => Some(field.clone()),
            Piece::Own(_) => None,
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

    // Blocking one field changes where others' inputs live, so repeat until nothing changes.
    loop {
        let mut newly_blocked: Vec<(StaticFieldKey, &'static str)> = Vec::new();
        plan.schedules.clear();

        // order every destination
        let mut incoming: BTreeMap<&String, Vec<&StaticFieldKey>> = BTreeMap::new();
        for field in wanted.keys() {
            if plan.movable.contains(field) && plan.units.contains_key(field) {
                incoming.entry(&wanted[field]).or_default().push(field);
            }
        }
        let leaving: HashSet<(&str, usize, usize)> = plan
            .units
            .iter()
            .filter(|(field, _)| plan.movable.contains(*field))
            .flat_map(|(_, u)| u.stmts.iter().map(|&s| (u.src.as_str(), u.block, s)))
            .collect();
        for (dst, fields) in &incoming {
            let clinit = clinit_of(dst);
            let straight = clinit.is_none_or(|c| c.blocks.len() == 1);
            if is_async(dst) {
                newly_blocked.extend(fields.iter().map(|f| {
                    (
                        (*f).clone(),
                        "the destination has an asynchronous initialiser",
                    )
                }));
                continue;
            }
            let mut nodes = Vec::new();
            if let Some(clinit) = clinit {
                if straight {
                    for (s, stmt) in clinit.blocks[0].stmts.iter().enumerate() {
                        if !leaving.contains(&(dst.as_str(), 0, s)) {
                            nodes.push(Node {
                                piece: Piece::Own(s),
                                refs: refs_of(stmt),
                                rank: (0, 0, 0, s),
                            });
                        }
                    }
                } else {
                    // incoming code goes in front of the loops, so it must not depend on them
                    let assigned: HashSet<StaticFieldKey> = clinit
                        .blocks
                        .iter()
                        .flat_map(|b| &b.stmts)
                        .filter_map(|s| refs_of(s).writes)
                        .collect();
                    let entry_once = blocks_run_once(clinit).first() == Some(&true);
                    for field in fields {
                        let unit = &plan.units[*field];
                        let src = clinit_of(&unit.src).expect("a unit comes from a <clinit>");
                        let depends = unit.stmts.iter().any(|&s| {
                            !refs_of(&src.blocks[unit.block].stmts[s])
                                .reads
                                .is_disjoint(&assigned)
                        });
                        if depends || !entry_once {
                            newly_blocked.push((
                                (*field).clone(),
                                "the destination's initialiser has loops it would depend on",
                            ));
                        }
                    }
                }
            }
            for field in fields {
                let unit = &plan.units[*field];
                let src = clinit_of(&unit.src).expect("a unit comes from a <clinit>");
                let mut refs = Refs::default();
                for &s in &unit.stmts {
                    let r = refs_of(&src.blocks[unit.block].stmts[s]);
                    refs.reads.extend(r.reads);
                    refs.calls.extend(r.calls);
                }
                refs.writes = Some((*field).clone());
                refs.also_writes = unit.also.clone();
                let last = *unit.stmts.last().expect("a unit has its PutStatic");
                nodes.push(Node {
                    piece: Piece::Incoming((*field).clone()),
                    refs,
                    rank: (1, lifted[&unit.src].0, unit.block, last),
                });
            }
            match order_nodes(&nodes, &mut calls) {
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
                    newly_blocked.push((
                        used.clone(),
                        "its array is used by code left in the declaring class's initialiser",
                    ));
                }
            };
            for (b, block) in clinit.blocks.iter().enumerate() {
                for used in terminator_reads(&block.terminator) {
                    keep_array(&used);
                }
                for (s, stmt) in block.stmts.iter().enumerate() {
                    let refs = refs_of(stmt);
                    // the unit this statement belongs to, if it is leaving
                    let unit_field = leaving.contains(&(class.as_str(), b, s)).then(|| {
                        plan.units
                            .iter()
                            .find(|(f, u)| {
                                plan.movable.contains(*f)
                                    && u.src == *class
                                    && u.block == b
                                    && u.stmts.contains(&s)
                            })
                            .map(|(f, _)| f.clone())
                            .expect("a leaving statement belongs to a unit")
                    });
                    if unit_field.is_none() {
                        refs.reads.iter().for_each(&mut keep_array);
                    }
                    let from = unit_field.as_ref().map_or_else(|| class.clone(), &home);
                    for used in refs.reads.iter().chain(refs.writes.iter()) {
                        if !internal.contains(&used.0) {
                            continue;
                        }
                        let to = home(used);
                        if to == from {
                            continue;
                        }
                        graph.entry(from.clone()).or_default().insert(to.clone());
                        let causes: Vec<StaticFieldKey> = unit_field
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
        }
    }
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

/// Renumbers every temporary, local variable and stack register of `method` upwards.
fn shift_names(method: &mut IrMethod, temp_shift: u32, slot_shift: u16) {
    let mut rename = |e: &mut IrExpr| match e {
        IrExpr::Temp(id, _) => *id += temp_shift,
        IrExpr::Local(local, _) => local.slot += slot_shift,
        IrExpr::StackReg(reg, _) => reg.slot += slot_shift,
        IrExpr::PostIncLocal { var, .. } => var.slot += slot_shift,
        _ => {}
    };
    for block in &mut method.blocks {
        for stmt in &mut block.stmts {
            match stmt {
                IrStmt::AssignLocal { dst, .. } => dst.slot += slot_shift,
                IrStmt::AssignTemp { id, .. } => *id += temp_shift,
                IrStmt::AssignStackReg { reg, .. } => reg.slot += slot_shift,
                _ => {}
            }
            walk_stmt(stmt, &mut rename);
        }
        match &mut block.terminator {
            IrTerminator::CondBranch { cond, .. } => walk_cond(cond, &mut rename),
            IrTerminator::Switch { expr, .. }
            | IrTerminator::Return(Some(expr))
            | IrTerminator::Throw(expr) => walk_expr(expr, &mut rename),
            _ => {}
        }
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

/// The new `<clinit>` statement lists, to be swapped in once every lifted class exists.
pub(super) struct Rewrite {
    /// `(source class, block, statement)` of every statement that leaves.
    removed: HashSet<(String, usize, usize)>,
    /// Destination class -> the statements that replace its entry block's (straight-line
    /// destination) or go in front of them.
    bodies: BTreeMap<String, (bool, Vec<IrStmt>)>,
}

impl LinkedInitPlan {
    /// Builds the new bodies. `clinit_of` returns the unmodified `<clinit>` of a class.
    pub(super) fn rewrite<'a>(&self, clinit_of: impl Fn(&str) -> Option<&'a IrMethod>) -> Rewrite {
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
            .collect();

        // temporaries are numbered per method: give the arriving ones numbers nothing else uses
        let mut next_temp = self
            .units
            .values()
            .map(|unit| &unit.src)
            .chain(self.schedules.keys())
            .filter_map(|class| clinit_of(class))
            .flat_map(|clinit| &clinit.blocks)
            .flat_map(|block| &block.stmts)
            .filter_map(|stmt| refs_of(stmt).temps.into_iter().max())
            .max()
            .map_or(0, |highest| highest + 1);

        let mut bodies = BTreeMap::new();
        for (dst, pieces) in &self.schedules {
            let own = clinit_of(dst);
            let straight = own.is_none_or(|c| c.blocks.len() == 1);
            let mut body = Vec::new();
            for piece in pieces {
                match piece {
                    Piece::Own(s) => {
                        let own = own.expect("own statements come from a <clinit>");
                        body.push(own.blocks[0].stmts[*s].clone());
                    }
                    Piece::Incoming(field) => {
                        let unit = &self.units[field];
                        let src = clinit_of(&unit.src).expect("a unit comes from a <clinit>");
                        let mut renamed: HashMap<u32, u32> = HashMap::new();
                        for &s in &unit.stmts {
                            let mut stmt = src.blocks[unit.block].stmts[s].clone();
                            let mut fresh = |id: u32| {
                                *renamed.entry(id).or_insert_with(|| {
                                    next_temp += 1;
                                    next_temp - 1
                                })
                            };
                            if let IrStmt::AssignTemp { id, .. } = &mut stmt {
                                *id = fresh(*id);
                            }
                            walk_stmt(&mut stmt, &mut |e| {
                                if let IrExpr::Temp(id, _) = e {
                                    *id = fresh(*id);
                                }
                            });
                            body.push(stmt);
                        }
                    }
                }
            }
            bodies.insert(dst.clone(), (straight, body));
        }
        Rewrite { removed, bodies }
    }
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
        if let Some((_, body)) = self.bodies.get(class)
            && let Some(entry) = clinit.blocks.first_mut()
        {
            if replaced {
                entry.stmts = body.clone();
            } else {
                entry.stmts.splice(0..0, body.iter().cloned());
            }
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
    fn only_code_that_runs_once_can_move() {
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
        assert!(plan.blocked.contains_key(&key("src", "looped")));
        assert!(plan.movable.contains(&key("src", "after")));
        assert_eq!(assigned(&after["dst"]), ["after"]);
        assert_eq!(assigned(&after["src"]), ["looped"]);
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
}
