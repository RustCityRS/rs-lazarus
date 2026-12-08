//! Host allow-lists.
//!
//! From the 2004 clients to RuneScape 3, a client compares the host of the page it was loaded from
//! with Jagex's own domains (and a few test addresses) and won't run anywhere else: the 2004
//! clients stop with "Error - unable to load game", later ones show `invalidhost`. A decompiled
//! client runs on whatever host serves it, so each comparison with one of those domains is taken
//! as a match: the check passes on any host, and no host is named in its place.

use super::{
    fold_short_circuit_branches, prune_unreachable_blocks, prune_unused_assignments,
    rewrite_stmt_exprs, rewrite_term_exprs, simplify_cfg,
};
use crate::types::{ClassHierarchy, CmpOp, IrCondition, IrExpr, IrMethod, IrTerminator};

/// Jagex's own domains. An allow-list compares the host with every one of them.
const JAGEX_DOMAINS: [&str; 2] = ["jagex.com", "runescape.com"];

/// The `String` methods a host is compared with.
const COMPARISONS: [&str; 5] = [
    "equals",
    "equalsIgnoreCase",
    "endsWith",
    "startsWith",
    "contains",
];

/// Makes every host allow-list accept any host. Returns how many methods held one.
pub fn accept_any_host(lifted_by_class: &mut [Vec<IrMethod>], hierarchy: &ClassHierarchy) -> usize {
    let mut changed = 0;
    for method in lifted_by_class.iter_mut().flatten() {
        if accept_any_host_in(method) {
            fold_constant_branches(method);
            simplify_cfg(method);
            fold_short_circuit_branches(method);
            simplify_cfg(method);
            prune_unused_assignments(method, hierarchy);
            changed += 1;
        }
    }
    changed
}

/// Takes the method's comparisons of a host with Jagex's domains as matches, where it compares
/// the same host with each of them. Whether it had any.
fn accept_any_host_in(method: &mut IrMethod) -> bool {
    let mut compared: Vec<(IrExpr, &'static str)> = Vec::new();
    visit_exprs(method, &mut |e| {
        if let Some((host, domain)) = domain_comparison(e)
            && !compared.iter().any(|(h, d)| h == host && *d == domain)
        {
            compared.push((host.clone(), domain));
        }
    });
    let hosts: Vec<IrExpr> = compared
        .iter()
        .filter(|(host, _)| {
            JAGEX_DOMAINS
                .iter()
                .all(|domain| compared.iter().any(|(h, d)| h == host && d == domain))
        })
        .map(|(host, _)| host.clone())
        .collect();
    if hosts.is_empty() {
        return false;
    }
    visit_exprs(method, &mut |e| {
        if domain_comparison(e).is_some_and(|(host, _)| hosts.contains(host)) {
            *e = IrExpr::IntConst(1);
        }
    });
    true
}

/// The host and domain of a comparison of a host with one of Jagex's domains.
fn domain_comparison(e: &IrExpr) -> Option<(&IrExpr, &'static str)> {
    let IrExpr::Invoke {
        method,
        receiver: Some(receiver),
        args,
        ..
    } = e
    else {
        return None;
    };
    if method.owner != "java/lang/String"
        || !COMPARISONS.contains(&method.name.as_str())
        || args.len() != 1
    {
        return None;
    }
    let (host, literal) = match (&**receiver, &args[0]) {
        (host, IrExpr::StringConst(literal)) | (IrExpr::StringConst(literal), host) => {
            (host, literal)
        }
        _ => return None,
    };
    if !plain_value(host) {
        return None;
    }
    let domain = literal.trim_start_matches('.').to_ascii_lowercase();
    JAGEX_DOMAINS
        .into_iter()
        .find(|d| *d == domain)
        .map(|d| (host, d))
}

/// A value read without side effects, which a comparison taken as a match no longer reads.
fn plain_value(e: &IrExpr) -> bool {
    match e {
        IrExpr::Local(..)
        | IrExpr::Temp(..)
        | IrExpr::StackReg(..)
        | IrExpr::This(_)
        | IrExpr::GetStatic { .. } => true,
        IrExpr::GetField { receiver, .. } => plain_value(receiver),
        _ => false,
    }
}

fn visit_exprs(method: &mut IrMethod, f: &mut impl FnMut(&mut IrExpr)) {
    for block in &mut method.blocks {
        for stmt in &mut block.stmts {
            rewrite_stmt_exprs(stmt, f);
        }
        rewrite_term_exprs(&mut block.terminator, f);
    }
}

/// A condition with what's known of it worked out.
enum Folded {
    Known(bool),
    Cond(IrCondition),
}

impl Folded {
    fn into_cond(self) -> IrCondition {
        match self {
            Folded::Cond(cond) => cond,
            Folded::Known(value) => IrCondition::IntCmp {
                op: if value { CmpOp::Ne } else { CmpOp::Eq },
                lhs: IrExpr::IntConst(1),
                rhs: IrExpr::IntConst(0),
            },
        }
    }
}

/// Works out the constant parts of a condition. An operand is only dropped where the condition
/// would never evaluate it (`true || b`, `false && b`) or where it is itself a constant.
fn fold(cond: IrCondition) -> Folded {
    match cond {
        IrCondition::IntCmp {
            op,
            lhs: IrExpr::IntConst(l),
            rhs: IrExpr::IntConst(r),
        } => Folded::Known(match op {
            CmpOp::Eq => l == r,
            CmpOp::Ne => l != r,
            CmpOp::Lt => l < r,
            CmpOp::Ge => l >= r,
            CmpOp::Gt => l > r,
            CmpOp::Le => l <= r,
        }),
        IrCondition::Or(a, b) => match fold(*a) {
            Folded::Known(true) => Folded::Known(true),
            Folded::Known(false) => fold(*b),
            Folded::Cond(a) => match fold(*b) {
                Folded::Known(false) => Folded::Cond(a),
                b => Folded::Cond(IrCondition::Or(Box::new(a), Box::new(b.into_cond()))),
            },
        },
        IrCondition::And(a, b) => match fold(*a) {
            Folded::Known(false) => Folded::Known(false),
            Folded::Known(true) => fold(*b),
            Folded::Cond(a) => match fold(*b) {
                Folded::Known(true) => Folded::Cond(a),
                b => Folded::Cond(IrCondition::And(Box::new(a), Box::new(b.into_cond()))),
            },
        },
        other => Folded::Cond(other),
    }
}

/// Branches on a known condition become jumps, and what they no longer reach goes.
fn fold_constant_branches(method: &mut IrMethod) {
    let mut folded = false;
    for block in &mut method.blocks {
        let target = match &mut block.terminator {
            IrTerminator::CondBranch {
                cond,
                true_target,
                false_target,
            } => match fold(cond.clone()) {
                Folded::Known(value) => Some(if value { *true_target } else { *false_target }),
                Folded::Cond(simpler) => {
                    *cond = simpler;
                    None
                }
            },
            _ => None,
        };
        if let Some(target) = target {
            block.terminator = IrTerminator::Goto(target);
            folded = true;
        }
    }
    if folded {
        prune_unreachable_blocks(method);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{InvokeKind, IrBlock, IrStmt, IrType, LocalVar, TypeBucket};
    use lazarus_classfile::{MemberRef, ReturnType};
    use std::collections::BTreeMap;

    fn host() -> IrExpr {
        IrExpr::Local(
            LocalVar {
                slot: 1,
                bucket: TypeBucket::Ref,
            },
            IrType::Ref("java/lang/String".into()),
        )
    }

    fn compare(name: &str, receiver: IrExpr, arg: IrExpr) -> IrCondition {
        IrCondition::IntCmp {
            op: CmpOp::Ne,
            lhs: IrExpr::Invoke {
                kind: InvokeKind::Virtual,
                method: MemberRef {
                    owner: "java/lang/String".into(),
                    name: name.into(),
                    descriptor: if name == "equals" {
                        "(Ljava/lang/Object;)Z".into()
                    } else {
                        "(Ljava/lang/String;)Z".into()
                    },
                    is_interface: false,
                },
                receiver: Some(Box::new(receiver)),
                args: vec![arg],
                ret_ty: IrType::Int,
            },
            rhs: IrExpr::IntConst(0),
        }
    }

    fn literal(s: &str) -> IrExpr {
        IrExpr::StringConst(s.into())
    }

    fn block(id: u32, stmts: Vec<IrStmt>, terminator: IrTerminator) -> IrBlock {
        IrBlock {
            id,
            start_pc: id,
            stmts,
            terminator,
            exception_edges: vec![],
            is_handler_entry: false,
            handler_catch_type: None,
        }
    }

    fn method(blocks: Vec<IrBlock>) -> IrMethod {
        IrMethod {
            class_name: "GameShell".into(),
            method_name: "checkHost".into(),
            descriptor: "(Ljava/lang/String;)Z".into(),
            is_static: false,
            params: vec![],
            return_type: ReturnType::Void,
            blocks,
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        }
    }

    fn or(a: IrCondition, b: IrCondition) -> IrCondition {
        IrCondition::Or(Box::new(a), Box::new(b))
    }

    fn show_error() -> IrStmt {
        IrStmt::Expr(IrExpr::Invoke {
            kind: InvokeKind::Virtual,
            method: MemberRef {
                owner: "GameShell".into(),
                name: "showError".into(),
                descriptor: "(Ljava/lang/String;)V".into(),
                is_interface: false,
            },
            receiver: Some(Box::new(IrExpr::This("GameShell".into()))),
            args: vec![literal("invalidhost")],
            ret_ty: IrType::Void,
        })
    }

    /// 2009-2012's shape: matching any domain returns true, else `invalidhost`.
    #[test]
    fn checks_from_464_on_return_true_for_any_host() {
        let cond = or(
            compare("equals", host(), literal("jagex.com")),
            or(
                compare("endsWith", host(), literal(".runescape.com")),
                compare("endsWith", host(), literal("127.0.0.1")),
            ),
        );
        let mut methods = [vec![method(vec![
            block(
                0,
                vec![],
                IrTerminator::CondBranch {
                    cond,
                    true_target: 1,
                    false_target: 2,
                },
            ),
            block(1, vec![], IrTerminator::Return(Some(IrExpr::IntConst(1)))),
            block(
                2,
                vec![show_error()],
                IrTerminator::Return(Some(IrExpr::IntConst(0))),
            ),
        ])]];
        assert_eq!(accept_any_host(&mut methods, &ClassHierarchy::default()), 1);
        let m = &methods[0][0];
        assert!(
            m.blocks.iter().all(|b| !b.stmts.contains(&show_error())),
            "{m:#?}"
        );
        assert!(
            m.blocks
                .iter()
                .any(|b| b.terminator == IrTerminator::Return(Some(IrExpr::IntConst(1))))
        );
    }

    /// 2004's shape: each domain on its own sets the flag.
    #[test]
    fn checks_from_2004_set_their_flag_for_any_host() {
        let flag = LocalVar {
            slot: 2,
            bucket: TypeBucket::Int,
        };
        let set_flag = IrStmt::AssignLocal {
            dst: flag,
            value: IrExpr::IntConst(1),
        };
        let mut methods = [vec![method(vec![
            block(
                0,
                vec![],
                IrTerminator::CondBranch {
                    cond: compare("endsWith", host(), literal("jagex.com")),
                    true_target: 1,
                    false_target: 2,
                },
            ),
            block(1, vec![set_flag.clone()], IrTerminator::Goto(2)),
            block(
                2,
                vec![],
                IrTerminator::CondBranch {
                    cond: compare("endsWith", host(), literal("runescape.com")),
                    true_target: 3,
                    false_target: 4,
                },
            ),
            block(3, vec![set_flag.clone()], IrTerminator::Goto(4)),
            block(
                4,
                vec![],
                IrTerminator::Return(Some(IrExpr::Local(flag, IrType::Int))),
            ),
        ])]];
        assert_eq!(accept_any_host(&mut methods, &ClassHierarchy::default()), 1);
        let m = &methods[0][0];
        assert!(
            !m.blocks
                .iter()
                .any(|b| matches!(b.terminator, IrTerminator::CondBranch { .. })),
            "{m:#?}"
        );
        assert!(m.blocks.iter().any(|b| b.stmts.contains(&set_flag)));
    }

    /// A comparison with one domain alone, or with a literal on both sides, isn't an allow-list.
    #[test]
    fn other_comparisons_stay() {
        for cond in [
            compare("endsWith", host(), literal("jagex.com")),
            or(
                compare("equals", literal("jagex.com"), literal("jagex.com")),
                compare("equals", literal("runescape.com"), literal("runescape.com")),
            ),
        ] {
            let original = method(vec![
                block(
                    0,
                    vec![],
                    IrTerminator::CondBranch {
                        cond,
                        true_target: 1,
                        false_target: 2,
                    },
                ),
                block(1, vec![], IrTerminator::Return(Some(IrExpr::IntConst(1)))),
                block(2, vec![], IrTerminator::Return(Some(IrExpr::IntConst(0)))),
            ]);
            let mut methods = [vec![original.clone()]];
            assert_eq!(accept_any_host(&mut methods, &ClassHierarchy::default()), 0);
            assert_eq!(methods[0][0], original);
        }
    }
}
