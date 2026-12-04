//! A checked traversal of an intrusive bucket table keeps its cursor in the current bucket.
//! The array identifies that bucket's sentinel. A direct next() after exhaustion need not
//! maintain this invariant, so the caller must establish it anew with a proven reset.

use super::{Generics, ListLayout, MethodKey};
use lazarus_classfile::{AccessFlags, ClassFile, MemberRef};
use lazarus_ir::{
    BinOp, CmpOp, IrBlock, IrCondition, IrExpr, IrMethod, IrStmt, IrTerminator, IrType,
};
use std::collections::{BTreeSet, HashSet};

pub(super) fn nonblocking(
    cf: &ClassFile,
    m: &IrMethod,
    async_methods: &BTreeSet<MethodKey>,
) -> bool {
    !async_methods.contains(&super::key(m))
        && cf.methods.iter().any(|info| {
            info.name == m.method_name
                && info.descriptor == m.descriptor
                && !info.access_flags.has(AccessFlags::SUPER_OR_SYNCHRONIZED)
        })
}

/// Only the table and its cursor can inspect its sentinel array. A third class writing a
/// link can splice a different bucket's sentinel into the traversed chain before reset().
pub(super) fn confined_storage(
    g: &Generics,
    cursor: &str,
    layout: &ListLayout,
    methods: &[Vec<IrMethod>],
) -> bool {
    let Some(head) = layout.heads.iter().next() else {
        return false;
    };
    let names_field = |f: &MemberRef, target: &MemberRef| {
        f.name == target.name
            && f.descriptor == target.descriptor
            && (f.owner == target.owner
                || g.resolve_field(&f.owner, &f.name, &f.descriptor).0 == target.owner)
    };
    for m in methods.iter().flatten() {
        let internal = m.class_name == head.owner || m.class_name == cursor;
        if internal && !keeps_head_array(m, |f| names_field(f, head), &head.owner) {
            return false;
        }
        for b in &m.blocks {
            for s in &b.stmts {
                if let IrStmt::PutField { field, .. } = s
                    && m.class_name != head.owner
                    && (names_field(field, head)
                        || layout
                            .links
                            .iter()
                            .any(|link| m.class_name != link.owner && names_field(field, link)))
                {
                    return false;
                }
            }
            if internal {
                continue;
            }
            for e in b
                .stmts
                .iter()
                .flat_map(crate::fields::stmt_exprs)
                .chain(crate::fields::term_exprs(&b.terminator))
            {
                let mut reads_heads = false;
                lazarus_ir::temps::visit_exprs_pub(e, &mut |v| {
                    reads_heads |=
                        matches!(v, IrExpr::GetField { field, .. } if names_field(field, head));
                });
                if reads_heads {
                    return false;
                }
            }
        }
    }
    true
}

/// Follow local copies of the bucket array. Reading a slot or its length is harmless, but
/// returning the array, handing it to an unknown callee, or publishing an alias lets other
/// code replace a sentinel before the next reset.
fn keeps_head_array(m: &IrMethod, head: impl Fn(&MemberRef) -> bool, table: &str) -> bool {
    let k = super::key(m);
    let uses_array = |e: &IrExpr, aliases: &HashSet<_>| {
        matches!(e, IrExpr::GetField { field, .. } if head(field))
            || super::location(&k, e).is_some_and(|l| aliases.contains(&l))
    };
    let statements = || m.blocks.iter().flat_map(|b| &b.stmts);
    let mut aliases = HashSet::new();
    loop {
        let n = aliases.len();
        for stmt in statements() {
            if let Some((loc, v)) = super::assignment(m, &k, stmt)
                && uses_array(v, &aliases)
            {
                aliases.insert(loc);
            }
        }
        if n == aliases.len() {
            break;
        }
    }
    let in_constructor = m.class_name == table && m.method_name == "<init>";
    let mut allowed = 0;
    for stmt in statements() {
        if matches!(stmt, IrStmt::PutField { field, value, .. }
            if head(field) && !(in_constructor && matches!(value, IrExpr::NewArray { .. })))
        {
            return false;
        }
        if super::assignment(m, &k, stmt).is_some_and(|(_, v)| uses_array(v, &aliases))
            || matches!(stmt, IrStmt::ArrayStore { array, .. } if in_constructor && uses_array(array, &aliases))
        {
            allowed += 1;
        }
    }
    let mut uses = 0;
    for b in &m.blocks {
        for expr in b
            .stmts
            .iter()
            .flat_map(crate::fields::stmt_exprs)
            .chain(crate::fields::term_exprs(&b.terminator))
        {
            lazarus_ir::temps::visit_exprs_pub(expr, &mut |v| {
                if uses_array(v, &aliases) {
                    uses += 1;
                }
                if matches!(v, IrExpr::ArrayLoad { array, .. } | IrExpr::ArrayLength(array) if uses_array(array, &aliases))
                {
                    allowed += 1;
                }
            });
        }
    }
    uses == allowed
}

/// The reset and return must apply to the very same stable field, without an intervening call.
pub(super) fn factory_resets(factory: &IrMethod, resets: &HashSet<MethodKey>) -> bool {
    let [b] = factory.blocks.as_slice() else {
        return false;
    };
    let [
        IrStmt::Expr(IrExpr::Invoke {
            method,
            receiver: Some(r),
            args,
            ..
        }),
    ] = b.stmts.as_slice()
    else {
        return false;
    };
    b.exception_edges.is_empty()
        && args.is_empty()
        && matches!(&b.terminator, IrTerminator::Return(Some(v)) if v == r.as_ref())
        && resets.contains(&(
            method.owner.clone(),
            method.name.clone(),
            method.descriptor.clone(),
        ))
}

struct BucketCursor {
    cursor: IrExpr,
    cursor_field: MemberRef,
    index: IrExpr,
    table: IrExpr,
    current_head: IrExpr,
    first_in_current: IrExpr,
    first_in_next: IrExpr,
    link: MemberRef,
}

fn read(receiver: &IrExpr, field: &MemberRef, ty: IrType) -> IrExpr {
    IrExpr::GetField {
        receiver: Box::new(receiver.clone()),
        field: field.clone(),
        ty,
    }
}

impl BucketCursor {
    /// reset() starts at the successor of the sentinel in bucket zero, with index one.
    fn from_reset(m: &IrMethod, layout: &ListLayout) -> Option<Self> {
        let [b] = m.blocks.as_slice() else {
            return None;
        };
        if !b.exception_edges.is_empty() || b.terminator != IrTerminator::Return(None) {
            return None;
        }
        let this = IrExpr::This(m.class_name.clone());
        let mut fields = HashSet::new();
        let (mut cursor, mut counter) = (None, None);
        for s in &b.stmts {
            let IrStmt::PutField {
                receiver,
                field,
                value,
            } = s
            else {
                return None;
            };
            if receiver != &this || field.owner != m.class_name || !fields.insert(field) {
                return None;
            }
            match value {
                IrExpr::Null => {}
                IrExpr::IntConst(1) if counter.is_none() => counter = Some(field),
                IrExpr::GetField {
                    field: link,
                    receiver,
                    ty,
                } if cursor.is_none() && layout.links.contains(link) => {
                    let IrExpr::ArrayLoad { elem, array, index } = receiver.as_ref() else {
                        return None;
                    };
                    let IrExpr::GetField {
                        field: heads,
                        receiver: table,
                        ..
                    } = array.as_ref()
                    else {
                        return None;
                    };
                    let IrExpr::GetField {
                        field: held,
                        receiver: owner,
                        ..
                    } = table.as_ref()
                    else {
                        return None;
                    };
                    if !layout.heads.contains(heads)
                        || layout.heads.len() != 1
                        || **index != IrExpr::IntConst(0)
                        || **owner != this
                    {
                        return None;
                    }
                    cursor = Some((field, link, ty, elem, array, table, held));
                }
                _ => return None,
            }
        }
        let (field, link, ty, elem, array, table, held) = cursor?;
        if fields.contains(held) {
            return None;
        }
        let counter = counter?;
        let index = read(&this, counter, IrType::Int);
        let head = |i| IrExpr::ArrayLoad {
            elem: elem.clone(),
            array: array.clone(),
            index: Box::new(i),
        };
        let current_head = head(IrExpr::BinOp {
            op: BinOp::ISub,
            lhs: Box::new(index.clone()),
            rhs: Box::new(IrExpr::IntConst(1)),
            ty: IrType::Int,
        });
        let next_head = head(IrExpr::PostIncField {
            receiver: Box::new(this.clone()),
            field: counter.clone(),
            delta: 1,
        });
        Some(Self {
            cursor: read(&this, field, ty.clone()),
            cursor_field: field.clone(),
            index,
            table: (**table).clone(),
            link: link.clone(),
            first_in_current: read(&current_head, link, ty.clone()),
            first_in_next: read(&next_head, link, ty.clone()),
            current_head,
        })
    }

    /// Returns the equal and unequal successors. Operand order matters for the bucket increment.
    fn compare(&self, b: &IrBlock, lhs: &IrExpr) -> Option<(u32, u32)> {
        let IrTerminator::CondBranch {
            cond: IrCondition::RefCmp { eq, lhs: a, rhs: z },
            true_target,
            false_target,
        } = &b.terminator
        else {
            return None;
        };
        if !b.stmts.is_empty() || a != lhs || z != &self.current_head {
            return None;
        }
        Some(if *eq {
            (*true_target, *false_target)
        } else {
            (*false_target, *true_target)
        })
    }

    fn sets_cursor(&self, b: &IrBlock, value: &IrExpr) -> bool {
        matches!(b.stmts.as_slice(), [IrStmt::PutField { field, receiver: IrExpr::This(_), value: v }]
            if field == &self.cursor_field && value == v)
    }

    /// hasNext returns true for a live cursor, or advances over empty buckets until it finds
    /// an element. An empty bucket leaves the cursor on its own sentinel before the next scan.
    fn has_next(&self, m: &IrMethod) -> Option<()> {
        let block = |id| m.blocks.iter().find(|b| b.id == id);
        let (scan, ready) = self.compare(m.blocks.first()?, &self.cursor)?;
        let ready = block(ready)?;
        let scan_block = block(scan)?;
        let IrTerminator::CondBranch {
            cond: IrCondition::IntCmp { op, lhs, rhs },
            true_target,
            false_target,
        } = &scan_block.terminator
        else {
            return None;
        };
        if !ready.stmts.is_empty()
            || ready.terminator != ret(1)
            || !scan_block.stmts.is_empty()
            || lhs != &self.index
            || !matches!(rhs, IrExpr::GetField { receiver, ty: IrType::Int, .. } if **receiver == self.table)
        {
            return None;
        }
        let (advance, end) = match op {
            CmpOp::Lt => (true_target, false_target),
            CmpOp::Ge => (false_target, true_target),
            _ => return None,
        };
        let end = block(*end)?;
        let (empty, occupied) = self.compare(block(*advance)?, &self.first_in_next)?;
        let empty = block(empty)?;
        let occupied = block(occupied)?;
        (end.stmts.is_empty()
            && end.terminator == ret(0)
            && self.sets_cursor(empty, &self.current_head)
            && empty.terminator == IrTerminator::Goto(scan)
            && self.sets_cursor(occupied, &self.first_in_current)
            && occupied.terminator == ret(1))
        .then_some(())
    }

    /// After a successful hasNext only the non-sentinel branch can run. It returns the old
    /// cursor and advances through exactly one link, preserving membership in the current bucket.
    fn next_when_ready(&self, m: &IrMethod) -> Option<()> {
        let (_, ready) = self.compare(m.blocks.first()?, &self.cursor)?;
        let ready = m.blocks.iter().find(|b| b.id == ready)?;
        let [
            IrStmt::AssignLocal { dst, value },
            advance,
            bookkeeping @ ..,
        ] = ready.stmts.as_slice()
        else {
            return None;
        };
        let saved = IrExpr::Local(*dst, self.cursor.ty());
        if value != &self.cursor || ready.terminator != IrTerminator::Return(Some(saved.clone())) {
            return None;
        }
        let successor = read(&saved, &self.link, self.cursor.ty());
        if !matches!(advance, IrStmt::PutField { field, receiver: IrExpr::This(_), value }
            if field == &self.cursor_field && value == &successor)
        {
            return None;
        }
        match bookkeeping {
            [] => Some(()),
            [
                IrStmt::PutField {
                    field,
                    receiver: IrExpr::This(_),
                    value,
                },
            ] if field != &self.cursor_field
                && field.descriptor == self.cursor_field.descriptor
                && value == &saved
                && !matches!(&self.table, IrExpr::GetField { field: held, .. } if field == held) =>
            {
                Some(())
            }
            _ => None,
        }
    }
}

fn ret(value: i32) -> IrTerminator {
    IrTerminator::Return(Some(IrExpr::IntConst(value)))
}

/// Convention-free proof over the fields and links already recovered from the collection.
pub(super) fn guarded_reset(
    reset: &IrMethod,
    has_next: &IrMethod,
    next: &IrMethod,
    layout: &ListLayout,
) -> bool {
    if has_next
        .blocks
        .iter()
        .chain(&next.blocks)
        .any(|b| !b.exception_edges.is_empty())
    {
        return false;
    }
    BucketCursor::from_reset(reset, layout)
        .is_some_and(|c| c.has_next(has_next).is_some() && c.next_when_ready(next).is_some())
}

#[cfg(test)]
mod tests;
