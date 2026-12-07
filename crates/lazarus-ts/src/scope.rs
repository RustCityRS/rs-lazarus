//! Where a method's locals are declared.
//!
//! A JVM local lives for the whole method, but `let` and `const` live in the block that declares
//! them. A local is declared at an assignment when every later use of it lies inside the same
//! block: then no value can reach a use from outside that block. Such a local is declared again
//! in each block that assigns it before using it. A config decoder's `count = buf.g1()` becomes
//! a `const count` in each branch that reads one, and no `let count: number;` sits at the top
//! of the method.
//!
//! The analysis walks the body as the emitter writes it and keeps the locals declared in each
//! enclosing block in scope. A local is declared when it is assigned at the top level of a block,
//! or in a `for` header, while no declaration of it is in scope. Every other use must find one
//! in scope. A local for which one does not is declared bare (`let x: T;`) before its first use
//! in the innermost block holding all of its uses, when every path into that block assigns it
//! before reading it: `let node: Node;` above an `if` whose two arms each assign it. Otherwise,
//! or when some read may come before any assignment, it is declared at the top of the method.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use lazarus_cfg::StructuredStmt;
use lazarus_ir::{IrCondition, IrExpr, IrStmt, LocalVar};

use crate::{count_refs_cond, count_refs_expr, count_refs_ir, count_refs_stmt_single};

/// How an assignment declares the local it assigns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Decl {
    /// `const x = v;`: nothing else assigns this declaration's variable.
    Const,
    /// `let x = v;`
    Let,
    /// `for (let x = v; …)`: the variable is dead once the loop ends.
    For,
}

/// The locals declared where they are assigned, and the assignments that declare them.
#[derive(Default)]
pub(crate) struct Scoping {
    /// Locals with no declaration at the top of the method.
    pub scoped: HashSet<LocalVar>,
    /// Declaring assignments, by address in the body being emitted.
    sites: HashMap<*const IrStmt, Decl>,
    /// Locals declared bare just before a statement of the body, by its address.
    bare: HashMap<*const StructuredStmt, Vec<LocalVar>>,
}

impl Scoping {
    /// How `st`, a statement of the analysed body, declares its local, if it does.
    pub fn decl(&self, st: &IrStmt) -> Option<Decl> {
        self.sites.get(&std::ptr::from_ref(st)).copied()
    }

    /// Whether `st` declares its local as `const` (`Some(true)`) or `let` (`Some(false)`).
    pub fn declares(&self, st: &IrStmt) -> Option<bool> {
        match self.decl(st)? {
            Decl::Const => Some(true),
            Decl::Let => Some(false),
            Decl::For => None,
        }
    }

    /// The locals declared bare just before `st`, a statement of the analysed body.
    pub fn bare_before(&self, st: &StructuredStmt) -> &[LocalVar] {
        self.bare
            .get(&std::ptr::from_ref(st))
            .map_or(&[], Vec::as_slice)
    }

    /// The local a `for` header declares for the loop alone.
    pub fn loop_local(&self, init: Option<&IrStmt>) -> Option<LocalVar> {
        match init? {
            st @ IrStmt::AssignLocal { dst, .. } if self.decl(st) == Some(Decl::For) => Some(*dst),
            _ => None,
        }
    }
}

/// Chooses where each of `candidates` is declared in `body`. `unassigned` are those some read
/// of which may come before any assignment: they keep their declaration at the top.
pub(crate) fn analyze(
    body: &[StructuredStmt],
    candidates: &HashSet<LocalVar>,
    unassigned: &HashSet<LocalVar>,
) -> Scoping {
    let mut walk = Walk {
        candidates,
        in_scope: HashMap::new(),
        failed: HashSet::new(),
        sites: HashMap::new(),
    };
    walk.block(body);
    let mut scoping = Scoping::default();
    for (site, (lv, decl)) in walk.sites {
        if !walk.failed.contains(&lv) {
            scoping.scoped.insert(lv);
            scoping.sites.insert(site, decl);
        }
    }
    let rest: BTreeSet<LocalVar> = walk.failed.difference(unassigned).copied().collect();
    let mut totals: BTreeMap<LocalVar, usize> = BTreeMap::new();
    for (lv, n) in body.iter().flat_map(refs_of) {
        *totals.entry(lv).or_default() += n;
    }
    let mut bare = Bare {
        totals: &totals,
        sites: &mut scoping.bare,
    };
    let per_stmt: Vec<_> = body.iter().map(refs_of).collect();
    // nothing reaches the method body's entry: its own locals go before their first use
    for lv in bare.descend(body, &per_stmt, rest) {
        bare.before_first_use(body, &per_stmt, lv);
    }
    scoping
        .scoped
        .extend(scoping.bare.values().flatten().copied());
    scoping
}

/// Bare declarations of the locals no assignment could declare.
struct Bare<'a> {
    /// Every local's references in the whole body.
    totals: &'a BTreeMap<LocalVar, usize>,
    sites: &'a mut HashMap<*const StructuredStmt, Vec<LocalVar>>,
}

impl Bare<'_> {
    /// `vars`, every reference to which lies in `block` (`per_stmt`: each statement's
    /// references): those a block inside one of its statements holds are placed there, and the
    /// rest, which only `block` holds, returned.
    fn descend(
        &mut self,
        block: &[StructuredStmt],
        per_stmt: &[BTreeMap<LocalVar, usize>],
        mut vars: BTreeSet<LocalVar>,
    ) -> BTreeSet<LocalVar> {
        let mut here = BTreeSet::new();
        for (st, refs) in block.iter().zip(per_stmt) {
            let held: BTreeSet<LocalVar> = vars
                .iter()
                .filter(|lv| refs.get(lv) == self.totals.get(lv))
                .copied()
                .collect();
            if !held.is_empty() {
                vars.retain(|lv| !held.contains(lv));
                here.extend(self.place(st, held));
            }
        }
        vars.extend(here);
        vars
    }

    /// `vars`, every reference to which lies in `s`: declared in the innermost block of `s`
    /// holding all of them, before its first use there. Returns those no block of `s` holds.
    fn place(&mut self, s: &StructuredStmt, mut vars: BTreeSet<LocalVar>) -> BTreeSet<LocalVar> {
        for block in child_blocks(s) {
            if vars.is_empty() {
                break;
            }
            let per_stmt: Vec<_> = block.iter().map(refs_of).collect();
            let mut refs: BTreeMap<LocalVar, usize> = BTreeMap::new();
            for (lv, n) in per_stmt.iter().flatten() {
                *refs.entry(*lv).or_default() += n;
            }
            let held: BTreeSet<LocalVar> = vars
                .iter()
                .filter(|lv| refs.get(lv) == self.totals.get(lv))
                .copied()
                .collect();
            if held.is_empty() {
                continue;
            }
            vars.retain(|lv| !held.contains(lv));
            for lv in self.descend(block, &per_stmt, held) {
                // a value can reach the block's entry: the declaration stays where it was
                if first_access(block, lv) != Access::Read {
                    self.before_first_use(block, &per_stmt, lv);
                }
            }
        }
        vars
    }

    fn before_first_use(
        &mut self,
        block: &[StructuredStmt],
        per_stmt: &[BTreeMap<LocalVar, usize>],
        lv: LocalVar,
    ) {
        if let Some(i) = per_stmt.iter().position(|r| r.contains_key(&lv)) {
            self.sites
                .entry(std::ptr::from_ref(&block[i]))
                .or_default()
                .push(lv);
        }
    }
}

/// Every local `s` references, with how often, its nested blocks included.
fn refs_of(s: &StructuredStmt) -> BTreeMap<LocalVar, usize> {
    let mut refs = BTreeMap::new();
    count_refs_stmt_single(
        s,
        &mut refs,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
    );
    refs
}

/// The blocks directly inside `s`, each its own scope when emitted. An `else` holding only an
/// `if` is written `else if`, with no block of its own to declare in: its arms are `s`'s.
fn child_blocks(s: &StructuredStmt) -> Vec<&[StructuredStmt]> {
    match s {
        StructuredStmt::If {
            then_body,
            else_body,
            ..
        } => match else_body.as_slice() {
            [chained @ StructuredStmt::If { .. }] => std::iter::once(then_body.as_slice())
                .chain(child_blocks(chained))
                .collect(),
            _ => vec![then_body, else_body],
        },
        StructuredStmt::While { body, .. }
        | StructuredStmt::For { body, .. }
        | StructuredStmt::DoWhile { body, .. }
        | StructuredStmt::Loop { body }
        | StructuredStmt::Block(body) => vec![body],
        StructuredStmt::Switch { cases, default, .. } => cases
            .iter()
            .map(|(_, b)| b.as_slice())
            .chain(std::iter::once(default.as_slice()))
            .collect(),
        StructuredStmt::TryCatch { try_body, catches } => std::iter::once(try_body.as_slice())
            .chain(catches.iter().map(|c| c.body.as_slice()))
            .collect(),
        StructuredStmt::Labeled { body, .. } => child_blocks(body),
        _ => Vec::new(),
    }
}

struct Walk<'a> {
    candidates: &'a HashSet<LocalVar>,
    /// Declarations visible here: each local's declaring assignment.
    in_scope: HashMap<LocalVar, *const IrStmt>,
    /// Locals used where no declaration is visible: declared at the top of the method.
    failed: HashSet<LocalVar>,
    sites: HashMap<*const IrStmt, (LocalVar, Decl)>,
}

impl Walk<'_> {
    fn block(&mut self, stmts: &[StructuredStmt]) {
        let outer = self.in_scope.clone();
        for (i, s) in stmts.iter().enumerate() {
            self.stmt(s, &stmts[i + 1..]);
        }
        self.in_scope = outer;
    }

    fn stmt(&mut self, s: &StructuredStmt, rest: &[StructuredStmt]) {
        match s {
            StructuredStmt::Ir(st) => self.ir(st, true),
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.cond(cond);
                self.block(then_body);
                self.block(else_body);
            }
            StructuredStmt::While { cond, body } => {
                self.cond(cond);
                self.block(body);
            }
            // the condition is outside the body's block
            StructuredStmt::DoWhile { body, cond } => {
                self.block(body);
                self.cond(cond);
            }
            StructuredStmt::Loop { body } | StructuredStmt::Block(body) => self.block(body),
            StructuredStmt::For {
                init,
                cond,
                step,
                body,
            } => {
                let mut loop_local = None;
                match init.as_deref() {
                    Some(st @ IrStmt::AssignLocal { dst, value })
                        if self.candidates.contains(dst) && !self.in_scope.contains_key(dst) =>
                    {
                        self.expr(value);
                        if !self.failed.contains(dst) {
                            if first_access(rest, *dst) == Access::Read {
                                // read after the loop: `let x = v; for (; …)` in this block
                                self.declare(*dst, st, Decl::Const);
                            } else {
                                self.declare(*dst, st, Decl::For);
                                loop_local = Some(*dst);
                            }
                        }
                    }
                    Some(st) => self.ir(st, false),
                    None => {}
                }
                self.cond(cond);
                if let Some(st) = step.as_deref() {
                    self.ir(st, false);
                }
                self.block(body);
                if let Some(lv) = loop_local {
                    self.in_scope.remove(&lv);
                }
            }
            StructuredStmt::Switch {
                expr,
                cases,
                default,
            } => {
                self.expr(expr);
                // the emitter braces every case
                for (_, body) in cases {
                    self.block(body);
                }
                self.block(default);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                self.block(try_body);
                for c in catches {
                    self.block(&c.body);
                }
            }
            StructuredStmt::Labeled { body, .. } => match body.as_ref() {
                // a declaration cannot be a labelled statement
                StructuredStmt::Ir(st) => self.ir(st, false),
                body => self.stmt(body, rest),
            },
            StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) => self.expr(e),
            StructuredStmt::ReturnBool(c) => self.cond(c),
            StructuredStmt::Dispatch { .. } => self.failed.extend(self.candidates),
            StructuredStmt::Break
            | StructuredStmt::BreakLabel(_)
            | StructuredStmt::Continue
            | StructuredStmt::ContinueLabel(_)
            | StructuredStmt::Return(None) => {}
        }
    }

    /// A statement; when `declares`, an assignment at the top of its block may declare.
    fn ir(&mut self, st: &IrStmt, declares: bool) {
        if let IrStmt::AssignLocal { dst, value } = st
            && self.candidates.contains(dst)
        {
            self.expr(value);
            if self.in_scope.contains_key(dst) || !declares {
                self.write(*dst);
            } else if !self.failed.contains(dst) {
                self.declare(*dst, st, Decl::Const);
            }
            return;
        }
        let (mut refs, mut writes) = (BTreeMap::new(), BTreeMap::new());
        count_refs_ir(
            st,
            &mut refs,
            &mut writes,
            &mut BTreeMap::new(),
            &mut BTreeMap::new(),
        );
        self.uses(&refs, &writes);
    }

    fn expr(&mut self, e: &IrExpr) {
        let (mut refs, mut writes) = (BTreeMap::new(), BTreeMap::new());
        count_refs_expr(e, &mut refs, &mut writes, &mut BTreeMap::new());
        self.uses(&refs, &writes);
    }

    fn cond(&mut self, c: &IrCondition) {
        let (mut refs, mut writes) = (BTreeMap::new(), BTreeMap::new());
        count_refs_cond(c, &mut refs, &mut writes, &mut BTreeMap::new());
        self.uses(&refs, &writes);
    }

    fn uses(&mut self, refs: &BTreeMap<LocalVar, usize>, writes: &BTreeMap<LocalVar, usize>) {
        for lv in writes.keys() {
            self.write(*lv);
        }
        for lv in refs.keys() {
            if !self.in_scope.contains_key(lv) && self.candidates.contains(lv) {
                self.failed.insert(*lv);
            }
        }
    }

    /// An assignment that does not declare: a `const` declaration becomes a `let`.
    fn write(&mut self, lv: LocalVar) {
        match self.in_scope.get(&lv) {
            Some(site) => {
                if let Some((_, decl @ Decl::Const)) = self.sites.get_mut(site) {
                    *decl = Decl::Let;
                }
            }
            None if self.candidates.contains(&lv) => {
                self.failed.insert(lv);
            }
            None => {}
        }
    }

    fn declare(&mut self, lv: LocalVar, st: &IrStmt, decl: Decl) {
        let site = std::ptr::from_ref(st);
        self.sites.insert(site, (lv, decl));
        self.in_scope.insert(lv, site);
    }
}

/// What `stmts` first do to a local on every path through them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    /// Nothing, or no read before an assignment.
    None,
    /// Assign it before any read.
    Write,
    /// May read it before assigning it.
    Read,
}

fn first_access(stmts: &[StructuredStmt], lv: LocalVar) -> Access {
    stmts
        .iter()
        .map(|s| stmt_access(s, lv))
        .find(|a| *a != Access::None)
        .unwrap_or(Access::None)
}

fn stmt_access(s: &StructuredStmt, lv: LocalVar) -> Access {
    let cond_reads = |c: &IrCondition| {
        let mut refs = BTreeMap::new();
        count_refs_cond(c, &mut refs, &mut BTreeMap::new(), &mut BTreeMap::new());
        refs.contains_key(&lv)
    };
    let reads = |a: Access| a == Access::Read;
    match s {
        StructuredStmt::Ir(st) => ir_access(st, lv),
        StructuredStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            if cond_reads(cond) {
                return Access::Read;
            }
            match (first_access(then_body, lv), first_access(else_body, lv)) {
                (Access::Read, _) | (_, Access::Read) => Access::Read,
                (Access::Write, Access::Write) => Access::Write,
                _ => Access::None,
            }
        }
        StructuredStmt::For {
            init,
            cond,
            step,
            body,
        } => {
            let init = init.as_deref().map_or(Access::None, |st| ir_access(st, lv));
            if init != Access::None {
                return init;
            }
            let step_reads = step.as_deref().is_some_and(|st| reads(ir_access(st, lv)));
            if cond_reads(cond) || reads(first_access(body, lv)) || step_reads {
                Access::Read
            } else {
                Access::None
            }
        }
        StructuredStmt::While { cond, body } => {
            if cond_reads(cond) || reads(first_access(body, lv)) {
                Access::Read
            } else {
                Access::None
            }
        }
        StructuredStmt::DoWhile { body, cond } => match first_access(body, lv) {
            Access::None if cond_reads(cond) => Access::Read,
            a => a,
        },
        StructuredStmt::Loop { body } | StructuredStmt::Block(body) => first_access(body, lv),
        StructuredStmt::Switch {
            expr,
            cases,
            default,
        } => {
            if expr_reads(expr, lv) {
                return Access::Read;
            }
            let arms: Vec<Access> = cases
                .iter()
                .map(|(_, b)| first_access(b, lv))
                .chain(std::iter::once(first_access(default, lv)))
                .collect();
            if arms.contains(&Access::Read) {
                Access::Read
            } else if arms.iter().all(|a| *a == Access::Write) {
                Access::Write
            } else {
                Access::None
            }
        }
        StructuredStmt::TryCatch { try_body, catches } => {
            let caught = catches.iter().any(|c| reads(first_access(&c.body, lv)));
            if caught || reads(first_access(try_body, lv)) {
                Access::Read
            } else {
                Access::None
            }
        }
        StructuredStmt::Labeled { body, .. } => stmt_access(body, lv),
        StructuredStmt::Return(Some(e)) | StructuredStmt::Throw(e) if expr_reads(e, lv) => {
            Access::Read
        }
        StructuredStmt::ReturnBool(c) if cond_reads(c) => Access::Read,
        StructuredStmt::Dispatch { .. } => Access::Read,
        _ => Access::None,
    }
}

fn ir_access(st: &IrStmt, lv: LocalVar) -> Access {
    if let IrStmt::AssignLocal { dst, value } = st
        && *dst == lv
    {
        return if expr_reads(value, lv) {
            Access::Read
        } else {
            Access::Write
        };
    }
    let mut refs = BTreeMap::new();
    count_refs_ir(
        st,
        &mut refs,
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
        &mut BTreeMap::new(),
    );
    if refs.contains_key(&lv) {
        Access::Read
    } else {
        Access::None
    }
}

fn expr_reads(e: &IrExpr, lv: LocalVar) -> bool {
    let mut refs = BTreeMap::new();
    count_refs_expr(e, &mut refs, &mut BTreeMap::new(), &mut BTreeMap::new());
    refs.contains_key(&lv)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_ir::{BinOp, CmpOp, IrType, TypeBucket};

    const X: LocalVar = LocalVar {
        slot: 1,
        bucket: TypeBucket::Int,
    };
    const N: LocalVar = LocalVar {
        slot: 9,
        bucket: TypeBucket::Int,
    };

    fn get(lv: LocalVar) -> IrExpr {
        IrExpr::Local(lv, IrType::Int)
    }

    fn set(lv: LocalVar, value: IrExpr) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::AssignLocal { dst: lv, value })
    }

    fn add(lv: LocalVar) -> IrExpr {
        IrExpr::BinOp {
            op: BinOp::IAdd,
            lhs: Box::new(get(lv)),
            rhs: Box::new(IrExpr::IntConst(1)),
            ty: IrType::Int,
        }
    }

    fn use_(lv: LocalVar) -> StructuredStmt {
        StructuredStmt::Ir(IrStmt::Expr(get(lv)))
    }

    fn below_n(lv: LocalVar) -> IrCondition {
        IrCondition::IntCmp {
            op: CmpOp::Lt,
            lhs: get(lv),
            rhs: get(N),
        }
    }

    fn when(then_body: Vec<StructuredStmt>, else_body: Vec<StructuredStmt>) -> StructuredStmt {
        StructuredStmt::If {
            cond: below_n(N),
            then_body,
            else_body,
        }
    }

    fn counted(body: Vec<StructuredStmt>) -> StructuredStmt {
        StructuredStmt::For {
            init: Some(Box::new(IrStmt::AssignLocal {
                dst: X,
                value: IrExpr::IntConst(0),
            })),
            cond: below_n(X),
            step: Some(Box::new(IrStmt::AssignLocal {
                dst: X,
                value: add(X),
            })),
            body,
        }
    }

    /// How each assignment of `X` in `body` declares it, in source order.
    fn decls(body: &[StructuredStmt]) -> Option<Vec<Option<Decl>>> {
        fn walk(stmts: &[StructuredStmt], scoping: &Scoping, out: &mut Vec<Option<Decl>>) {
            for s in stmts {
                match s {
                    StructuredStmt::Ir(st @ IrStmt::AssignLocal { dst: X, .. }) => {
                        out.push(scoping.decl(st));
                    }
                    StructuredStmt::If {
                        then_body,
                        else_body,
                        ..
                    } => {
                        walk(then_body, scoping, out);
                        walk(else_body, scoping, out);
                    }
                    StructuredStmt::For { init, body, .. } => {
                        if let Some(st) = init {
                            out.push(scoping.decl(st));
                        }
                        walk(body, scoping, out);
                    }
                    StructuredStmt::DoWhile { body, .. } => walk(body, scoping, out),
                    _ => {}
                }
            }
        }
        let scoping = analyze(body, &HashSet::from([X]), &HashSet::new());
        let mut out = Vec::new();
        walk(body, &scoping, &mut out);
        scoping.scoped.contains(&X).then_some(out)
    }

    #[test]
    fn each_branch_declares_the_local_it_assigns_before_reading() {
        let body = [when(
            vec![set(X, IrExpr::IntConst(1)), use_(X)],
            vec![set(X, IrExpr::IntConst(2)), set(X, add(X)), use_(X)],
        )];
        assert_eq!(
            decls(&body),
            Some(vec![Some(Decl::Const), Some(Decl::Let), None])
        );
    }

    #[test]
    fn an_assignment_inside_the_declaring_block_does_not_declare_again() {
        let body = [
            set(X, IrExpr::IntConst(0)),
            when(vec![set(X, IrExpr::IntConst(1))], vec![]),
            use_(X),
        ];
        assert_eq!(decls(&body), Some(vec![Some(Decl::Let), None]));
    }

    #[test]
    fn a_value_that_leaves_its_block_is_not_declared_by_an_assignment_there() {
        let assigned_in_branches = [
            when(
                vec![set(X, IrExpr::IntConst(1))],
                vec![set(X, IrExpr::IntConst(2))],
            ),
            use_(X),
        ];
        assert_eq!(decls(&assigned_in_branches), Some(vec![None, None]));
        assert_eq!(bare(&assigned_in_branches, false, 0), (vec![X], true));
        // a `do`/`while` condition is outside the body's block
        let checked_after = [StructuredStmt::DoWhile {
            body: vec![set(X, IrExpr::IntConst(1))],
            cond: below_n(X),
        }];
        assert_eq!(decls(&checked_after), Some(vec![None]));
        assert_eq!(bare(&checked_after, false, 0), (vec![X], true));
        // reads before assigning in its block: left at the top
        let read_first = [when(vec![use_(X), set(X, IrExpr::IntConst(1))], vec![])];
        assert_eq!(decls(&read_first), None);
        let reads_itself = [when(vec![set(X, add(X))], vec![])];
        assert_eq!(decls(&reads_itself), None);
    }

    #[test]
    fn a_loop_counter_is_declared_by_its_loop_unless_read_after_it() {
        let loops = [counted(vec![use_(X)]), counted(vec![use_(X)])];
        assert_eq!(decls(&loops), Some(vec![Some(Decl::For), Some(Decl::For)]));
        // the step assigns it again, so it is a `let` before the loop
        let read_after = [counted(vec![]), use_(X)];
        assert_eq!(decls(&read_after), Some(vec![Some(Decl::Let)]));
        // dead after the loop until assigned again
        let reused = [counted(vec![]), set(X, IrExpr::IntConst(5)), use_(X)];
        assert_eq!(
            decls(&reused),
            Some(vec![Some(Decl::For), Some(Decl::Const)])
        );
    }
    /// The locals declared bare before `body[at]`, or before the `at`th statement of the loop
    /// `body` holds, and whether `X` is declared anywhere but the top.
    fn bare(body: &[StructuredStmt], looped: bool, at: usize) -> (Vec<LocalVar>, bool) {
        let scoping = analyze(body, &HashSet::from([X]), &HashSet::new());
        let st = match &body[0] {
            StructuredStmt::While { body, .. } if looped => &body[at],
            _ => &body[at],
        };
        (
            scoping.bare_before(st).to_vec(),
            scoping.scoped.contains(&X),
        )
    }

    #[test]
    fn a_local_every_arm_assigns_is_declared_bare_before_the_arms() {
        let arms = when(
            vec![set(X, IrExpr::IntConst(1))],
            vec![set(X, IrExpr::IntConst(2))],
        );
        let looped = |body| StructuredStmt::While {
            cond: below_n(N),
            body,
        };
        let per_iteration = [looped(vec![arms.clone(), use_(X)])];
        assert_eq!(bare(&per_iteration, true, 0), (vec![X], true));
        // the previous iteration's value is read: declared at the top
        let carried = [looped(vec![use_(X), arms.clone()])];
        assert_eq!(bare(&carried, true, 1), (vec![], false));
        // in the method body, before the first use
        let top = [use_(N), arms, use_(X)];
        assert_eq!(bare(&top, false, 1), (vec![X], true));
        let unassigned = analyze(&top, &HashSet::from([X]), &HashSet::from([X]));
        assert!(!unassigned.scoped.contains(&X));
    }

    #[test]
    fn an_else_if_chain_declares_before_the_chain_not_inside_an_else() {
        // `if (..) {} else if (..) { if (..) x = 1 else x = 2; use(x) } else { same }`: the
        // chained `if` holds every use but has no block of its own to declare `x` in
        let assigns = || {
            when(
                vec![set(X, IrExpr::IntConst(1))],
                vec![set(X, IrExpr::IntConst(2))],
            )
        };
        let chain = when(
            vec![],
            vec![when(vec![assigns(), use_(X)], vec![assigns(), use_(X)])],
        );
        let body = [StructuredStmt::While {
            cond: below_n(N),
            body: vec![chain],
        }];
        assert_eq!(bare(&body, true, 0), (vec![X], true));
    }
}
