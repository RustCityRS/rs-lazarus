//! Counted loops that store an invariant value to each successive array element.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use lazarus_cfg::StructuredStmt;
use lazarus_ir::{
    ArrayElemType, BinOp, ClassHierarchy, CmpOp, IrCondition, IrExpr, IrMethod, IrStmt, IrType,
    LocalVar, NonNullSigs,
};

use crate::fields::{FieldFacts, FieldKey, allocation_length, record_array_length};
use crate::{MethodEmitCtx, Result, strip_outer_parens_safe};

pub(super) struct ArrayFills<'a> {
    fields: &'a FieldFacts,
    local_lengths: HashMap<LocalVar, Option<i32>>,
    non_null: &'a NonNullSigs,
    hierarchy: &'a ClassHierarchy,
    this_class: &'a str,
    lazy: &'a BTreeSet<String>,
}

struct Store<'a> {
    elem: &'a ArrayElemType,
    array: &'a IrExpr,
    value: &'a IrExpr,
    end: Option<i32>,
}

pub(super) struct Fill<'a> {
    pub index: LocalVar,
    stores: Vec<Store<'a>>,
}

fn field_key(expr: &IrExpr) -> Option<FieldKey> {
    match expr {
        IrExpr::GetStatic { field, .. } | IrExpr::GetField { field, .. } => Some((
            field.owner.clone(),
            field.name.clone(),
            field.descriptor.clone(),
        )),
        _ => None,
    }
}

impl<'a> ArrayFills<'a> {
    pub fn new(
        ir: &'a IrMethod,
        fields: &'a FieldFacts,
        non_null: &'a NonNullSigs,
        hierarchy: &'a ClassHierarchy,
        lazy: &'a BTreeSet<String>,
    ) -> Self {
        let mut local_lengths = HashMap::new();
        for stmt in ir.blocks.iter().flat_map(|b| &b.stmts) {
            if let IrStmt::AssignLocal { dst, value } = stmt
                && matches!(ir.locals.get(dst), Some(IrType::Array(_)))
                && !matches!(value, IrExpr::Null)
            {
                let size = allocation_length(value).or_else(|| {
                    field_key(value).and_then(|k| fields.array_lengths.get(&k).copied())
                });
                record_array_length(&mut local_lengths, *dst, size);
            }
        }
        Self {
            fields,
            local_lengths,
            non_null,
            hierarchy,
            this_class: &ir.class_name,
            lazy,
        }
    }

    // Reads moved out of the loop must be stable and safe even when the loop runs zero times.
    // In particular, an array load may observe an earlier store through an alias.
    fn invariant(&self, e: &IrExpr, index: LocalVar) -> bool {
        match e {
            IrExpr::Local(v, _) => *v != index,
            IrExpr::This(_)
            | IrExpr::StackReg(..)
            | IrExpr::Null
            | IrExpr::IntConst(_)
            | IrExpr::LongConst(_)
            | IrExpr::FloatConst(_)
            | IrExpr::DoubleConst(_) => true,
            IrExpr::GetStatic { field, .. } => {
                (field.owner == self.this_class || !self.lazy.contains(&field.owner))
                    && self.hierarchy.is_nonvolatile_field(field)
            }
            IrExpr::GetField {
                field, receiver, ..
            } => {
                (matches!(**receiver, IrExpr::This(_))
                    || field_key(receiver)
                        .is_some_and(|k| self.non_null.non_null_fields.contains(&k)))
                    && self.invariant(receiver, index)
                    && self.hierarchy.is_nonvolatile_field(field)
            }
            IrExpr::UnOp { operand, .. } => self.invariant(operand, index),
            _ => false,
        }
    }

    fn length(&self, array: &IrExpr) -> Option<i32> {
        match array {
            IrExpr::Local(var, _) => self.local_lengths.get(var).copied().flatten(),
            _ => self.fields.array_lengths.get(&field_key(array)?).copied(),
        }
    }

    pub(super) fn recognize<'s>(&self, s: &'s StructuredStmt) -> Option<Fill<'s>> {
        let StructuredStmt::For {
            init: Some(init),
            cond: IrCondition::IntCmp { op, lhs, rhs },
            step: Some(step),
            body,
        } = s
        else {
            return None;
        };
        let IrStmt::AssignLocal {
            dst,
            value: IrExpr::IntConst(0),
        } = init.as_ref()
        else {
            return None;
        };
        let (counter, bound) = match op {
            CmpOp::Lt => (lhs, rhs),
            CmpOp::Gt => (rhs, lhs),
            _ => return None,
        };
        if !matches!(counter, IrExpr::Local(i, IrType::Int) if i == dst) {
            return None;
        }
        match step.as_ref() {
            IrStmt::Expr(IrExpr::PostIncLocal { var, delta: 1 }) if var == dst => {}
            IrStmt::AssignLocal {
                dst: var,
                value:
                    IrExpr::BinOp {
                        op: BinOp::IAdd,
                        lhs,
                        rhs,
                        ..
                    },
            } if var == dst
                && ((lhs.as_ref() == counter && **rhs == IrExpr::IntConst(1))
                    || (rhs.as_ref() == counter && **lhs == IrExpr::IntConst(1))) => {}
            _ => return None,
        }

        let Some(StructuredStmt::Ir(IrStmt::ArrayStore { array: first, .. })) = body.first() else {
            return None;
        };
        let fixed_count = match bound {
            IrExpr::IntConst(n) if *n > 0 => Some(*n),
            // Reading the first target's length must still throw before any stores if it is null.
            IrExpr::ArrayLength(a) if a.as_ref() == first => self.length(first).filter(|n| *n > 0),
            _ => return None,
        };
        let mut stores = Vec::with_capacity(body.len());
        for stmt in body {
            let StructuredStmt::Ir(IrStmt::ArrayStore {
                elem,
                array,
                index,
                value,
            }) = stmt
            else {
                return None;
            };
            let IrType::Array(array_elem) = array.ty() else {
                return None;
            };
            let compatible = match (array_elem.as_ref(), elem) {
                // A null store succeeds for every runtime component type, including covariant arrays.
                (
                    ArrayElemType::Ref(_) | ArrayElemType::Array(_),
                    ArrayElemType::Ref(_) | ArrayElemType::Array(_),
                ) => matches!(value, IrExpr::Null),
                (actual, stored) => actual == stored,
            };
            if index != counter
                || !compatible
                || !self.invariant(array, *dst)
                || !self.invariant(value, *dst)
            {
                return None;
            }
            let end = if matches!(bound, IrExpr::ArrayLength(a) if a.as_ref() == array) {
                None
            } else {
                let count = fixed_count?;
                let length = self.length(array)?;
                if count > length {
                    return None;
                }
                (count != length).then_some(count)
            };
            stores.push(Store {
                elem,
                array,
                value,
                end,
            });
        }
        Some(Fill {
            index: *dst,
            stores,
        })
    }
}

impl MethodEmitCtx<'_> {
    pub(super) fn emit_array_fill(
        &mut self,
        fill: Fill<'_>,
        indent: usize,
        out: &mut String,
    ) -> Result<()> {
        let pad = "    ".repeat(indent);
        let mut nullable = Vec::new();
        let mut targets = Vec::new();
        for store in &fill.stores {
            if !targets.contains(&store.array) {
                let teardown_only = matches!(store.array, IrExpr::GetStatic { .. })
                    && field_key(store.array).is_some_and(|k| {
                        self.array_fills.fields.non_null_until_shutdown.contains(&k)
                    });
                if !targets.is_empty() && !self.expr_is_ts_non_null(store.array) && !teardown_only {
                    nullable.push(format!("{} === null", self.emit_expr(store.array)?));
                }
                targets.push(store.array);
            }
        }
        // If a later array is null, the JVM performs the preceding stores at index zero before
        // throwing. Only that first iteration is reachable here: all non-null arrays have room.
        if !nullable.is_empty() {
            let _ = writeln!(out, "{pad}if ({}) {{", nullable.join(" || "));
            for store in &fill.stores {
                self.emit_ir_stmt(
                    &IrStmt::ArrayStore {
                        elem: store.elem.clone(),
                        array: store.array.clone(),
                        index: IrExpr::IntConst(0),
                        value: store.value.clone(),
                    },
                    indent + 1,
                    out,
                )?;
            }
            let _ = writeln!(out, "{pad}}}");
        }
        for store in &fill.stores {
            let target = self.emit_raw_array(store.array, &store.array.ty())?;
            let val = self.emit_expr_as_ir_type(store.value, &store.elem.to_ir_type())?;
            let value = match (store.elem, store.value) {
                (ArrayElemType::Boolean, IrExpr::IntConst(n)) => (n & 1).to_string(),
                (ArrayElemType::Boolean, _) => format!("({val}) & 1"),
                _ => strip_outer_parens_safe(&val).to_owned(),
            };
            let end = store.end.map_or_else(String::new, |n| format!(", 0, {n}"));
            let _ = writeln!(out, "{pad}{target}.fill({value}{end});");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_ir::TypeBucket;

    const INDEX: LocalVar = LocalVar {
        slot: 0,
        bucket: TypeBucket::Int,
    };

    fn array(slot: u16) -> IrExpr {
        IrExpr::Local(
            LocalVar {
                slot,
                bucket: TypeBucket::Ref,
            },
            IrType::Array(Box::new(ArrayElemType::Int)),
        )
    }

    fn counted_stores(bound: IrExpr, stores: &[(IrExpr, IrExpr)]) -> StructuredStmt {
        let index = IrExpr::Local(INDEX, IrType::Int);
        StructuredStmt::For {
            init: Some(Box::new(IrStmt::AssignLocal {
                dst: INDEX,
                value: IrExpr::IntConst(0),
            })),
            cond: IrCondition::IntCmp {
                op: CmpOp::Lt,
                lhs: index.clone(),
                rhs: bound,
            },
            step: Some(Box::new(IrStmt::Expr(IrExpr::PostIncLocal {
                var: INDEX,
                delta: 1,
            }))),
            body: stores
                .iter()
                .map(|(array, value)| {
                    StructuredStmt::Ir(IrStmt::ArrayStore {
                        elem: ArrayElemType::Int,
                        array: array.clone(),
                        index: index.clone(),
                        value: value.clone(),
                    })
                })
                .collect(),
        }
    }

    fn fill_ends(stmt: &StructuredStmt, lengths: &[(u16, i32)]) -> Option<Vec<Option<i32>>> {
        let facts = ArrayFills {
            fields: &FieldFacts::default(),
            local_lengths: lengths
                .iter()
                .map(|(slot, n)| {
                    (
                        LocalVar {
                            slot: *slot,
                            bucket: TypeBucket::Ref,
                        },
                        Some(*n),
                    )
                })
                .collect(),
            non_null: &NonNullSigs::default(),
            hierarchy: &ClassHierarchy::default(),
            this_class: "Example",
            lazy: &BTreeSet::new(),
        };
        Some(
            facts
                .recognize(stmt)?
                .stores
                .into_iter()
                .map(|s| s.end)
                .collect(),
        )
    }

    #[test]
    fn literal_bounds_need_room_in_every_array_and_preserve_the_tail() {
        let stores = [
            (array(1), IrExpr::IntConst(7)),
            (array(2), IrExpr::IntConst(-1)),
        ];
        let loop_ = counted_stores(IrExpr::IntConst(4), &stores);
        assert_eq!(
            fill_ends(&loop_, &[(1, 4), (2, 6)]),
            Some(vec![None, Some(4)])
        );
        assert_eq!(fill_ends(&loop_, &[(1, 4), (2, 3)]), None);
        assert_eq!(fill_ends(&loop_, &[(1, 4)]), None);
        assert_eq!(
            fill_ends(
                &counted_stores(IrExpr::IntConst(0), &stores),
                &[(1, 4), (2, 4)]
            ),
            None
        );
        let by_length = counted_stores(IrExpr::ArrayLength(Box::new(array(1))), &stores);
        assert_eq!(
            fill_ends(&by_length, &[(1, 4), (2, 6)]),
            Some(vec![None, Some(4)])
        );
        assert_eq!(fill_ends(&by_length, &[(1, 0), (2, 6)]), None);
    }

    #[test]
    fn own_length_needs_no_fixed_size_but_rhs_must_be_safe_to_evaluate_once() {
        let a = array(1);
        let bound = IrExpr::ArrayLength(Box::new(a.clone()));
        let counter = IrExpr::Local(INDEX, IrType::Int);
        let value = IrExpr::Local(
            LocalVar {
                slot: 2,
                bucket: TypeBucket::Int,
            },
            IrType::Int,
        );
        let loop_ = counted_stores(bound.clone(), &[(a.clone(), value)]);
        assert_eq!(fill_ends(&loop_, &[]), Some(vec![None]));
        assert_eq!(
            fill_ends(
                &counted_stores(bound.clone(), &[(array(3), IrExpr::IntConst(0))]),
                &[]
            ),
            None
        );

        for value in [
            counter,
            IrExpr::PostIncLocal {
                var: LocalVar {
                    slot: 2,
                    bucket: TypeBucket::Int,
                },
                delta: 1,
            },
            IrExpr::ArrayLoad {
                elem: ArrayElemType::Int,
                array: Box::new(a.clone()),
                index: Box::new(IrExpr::IntConst(0)),
            },
        ] {
            assert_eq!(
                fill_ends(&counted_stores(bound.clone(), &[(a.clone(), value)]), &[]),
                None
            );
        }
        let mut strided = loop_;
        if let StructuredStmt::For { step, .. } = &mut strided {
            *step = Some(Box::new(IrStmt::Expr(IrExpr::PostIncLocal {
                var: INDEX,
                delta: 2,
            })));
        }
        assert_eq!(fill_ends(&strided, &[]), None);
    }

    #[test]
    fn an_unknown_or_different_definition_permanently_rules_out_a_fixed_length() {
        for conflicting in [None, Some(3)] {
            let mut lengths = HashMap::new();
            for len in [Some(4), Some(4)] {
                record_array_length(&mut lengths, 0, len);
            }
            assert_eq!(lengths[&0], Some(4));
            for len in [conflicting, Some(4)] {
                record_array_length(&mut lengths, 0, len);
            }
            assert_eq!(lengths[&0], None);
        }
    }
}
