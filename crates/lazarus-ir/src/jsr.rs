use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use lazarus_classfile::{CodeAttribute, DecodedInstruction, ExceptionEntry, Instruction};

/// Inline all `jsr` / `ret` subroutines in a `CodeAttribute` into standard `goto` branches.
///
/// Early Java 1.1–1.5 RS2 clients use `jsr`/`ret` for `finally` and `synchronized` cleanup
/// blocks. Inlining them before abstract stack simulation eliminates `ReturnAddress` values
/// cleanly and produces standard bytecode CFG edges.
pub fn inline_jsr_ret(code: &CodeAttribute) -> CodeAttribute {
    if !code.instructions.iter().any(|i| i.op.is_jsr_or_ret()) {
        return code.clone();
    }

    let mut insns = code.instructions.clone();
    let mut ex_table = code.exception_table.clone();

    // Limit iterations to guard against pathological/malformed nested jsr cycles
    for _pass in 0..16 {
        let jsr_pos = insns
            .iter()
            .position(|i| matches!(i.op, Instruction::Jsr(_)));
        let Some(pos) = jsr_pos else {
            break;
        };

        let jsr_pc = insns[pos].pc;
        let Instruction::Jsr(sub_entry) = insns[pos].op else {
            unreachable!()
        };
        let return_pc = insns
            .get(pos + 1)
            .map(|i| i.pc)
            .unwrap_or(jsr_pc + insns[pos].len);

        let pc_to_idx: HashMap<u32, usize> = insns
            .iter()
            .enumerate()
            .map(|(i, ins)| (ins.pc, i))
            .collect();

        // Discover the local variable slot where the subroutine stores the return address
        // (conventionally the very first instruction at `sub_entry` is `astore N`).
        let ret_slot = pc_to_idx
            .get(&sub_entry)
            .and_then(|&idx| match insns[idx].op {
                Instruction::AStore(slot) => Some(slot),
                _ => None,
            });

        // Collect all instructions reachable inside this subroutine without crossing a matching `ret`
        let mut sub_pcs: BTreeSet<u32> = BTreeSet::new();
        let mut queue: VecDeque<u32> = VecDeque::new();
        if pc_to_idx.contains_key(&sub_entry) {
            sub_pcs.insert(sub_entry);
            queue.push_back(sub_entry);
        }

        while let Some(pc) = queue.pop_front() {
            let idx = pc_to_idx[&pc];
            let ins = &insns[idx];
            if let Instruction::Ret(slot) = ins.op {
                if ret_slot.is_none() || ret_slot == Some(slot) {
                    continue;
                }
            }
            for target in ins.op.branch_targets() {
                if pc_to_idx.contains_key(&target) && sub_pcs.insert(target) {
                    queue.push_back(target);
                }
            }
            if ins.op.falls_through()
                && let Some(next) = insns.get(idx + 1)
                && sub_pcs.insert(next.pc)
            {
                queue.push_back(next.pc);
            }
        }

        if sub_pcs.is_empty() {
            insns[pos].op = Instruction::Nop;
            continue;
        }

        // Allocate fresh PCs for the cloned subroutine body
        let mut next_pc = insns
            .last()
            .map(|i| i.pc.saturating_add(i.len).saturating_add(1))
            .unwrap_or(0);
        let mut pc_map: BTreeMap<u32, u32> = BTreeMap::new();
        for &old_pc in &sub_pcs {
            let idx = pc_to_idx[&old_pc];
            pc_map.insert(old_pc, next_pc);
            next_pc = next_pc.saturating_add(insns[idx].len.max(1));
        }

        let cloned_entry = pc_map[&sub_entry];
        let mut cloned_insns = Vec::with_capacity(sub_pcs.len());
        for &old_pc in &sub_pcs {
            let orig = &insns[pc_to_idx[&old_pc]];
            let new_pc = pc_map[&old_pc];
            let new_op = if old_pc == sub_entry && matches!(orig.op, Instruction::AStore(_)) {
                // Drop the return-address astore so the stack remains balanced (jsr no longer pushes)
                Instruction::Nop
            } else if let Instruction::Ret(slot) = orig.op
                && (ret_slot.is_none() || ret_slot == Some(slot))
            {
                Instruction::Goto(return_pc)
            } else {
                remap_branch_targets(&orig.op, &pc_map)
            };
            cloned_insns.push(DecodedInstruction {
                pc: new_pc,
                len: orig.len,
                op: new_op,
            });
        }

        // Duplicate any exception entries strictly covering the subroutine
        let sub_min = *sub_pcs.iter().next().unwrap();
        let sub_max = *sub_pcs.iter().next_back().unwrap();
        let mut new_ex = Vec::new();
        for ex in &ex_table {
            let s = ex.start_pc as u32;
            let e = ex.end_pc as u32;
            if s >= sub_min && s <= sub_max && e <= sub_max + 4 {
                if let (Some(&ns), Some(&ne)) = (pc_map.get(&s), pc_map.get(&sub_max)) {
                    let nh = pc_map
                        .get(&(ex.handler_pc as u32))
                        .copied()
                        .unwrap_or(ex.handler_pc as u32);
                    if let (Ok(ns16), Ok(ne16), Ok(nh16)) =
                        (u16::try_from(ns), u16::try_from(ne + 1), u16::try_from(nh))
                    {
                        new_ex.push(ExceptionEntry {
                            start_pc: ns16,
                            end_pc: ne16,
                            handler_pc: nh16,
                            catch_type: ex.catch_type.clone(),
                        });
                    }
                }
            }
        }
        ex_table.extend(new_ex);

        // Replace `jsr` with `goto cloned_entry`
        insns[pos].op = Instruction::Goto(cloned_entry);
        insns.extend(cloned_insns);
    }

    // Remove any dead original subroutine instructions that still contain `ret` if unreachable
    CodeAttribute {
        max_stack: code.max_stack,
        max_locals: code.max_locals,
        raw_code: code.raw_code.clone(),
        instructions: insns,
        exception_table: ex_table,
        line_numbers: code.line_numbers.clone(),
        local_variables: code.local_variables.clone(),
    }
}

fn remap_branch_targets(op: &Instruction, map: &BTreeMap<u32, u32>) -> Instruction {
    let r = |t: u32| map.get(&t).copied().unwrap_or(t);
    match op {
        Instruction::IfEq(t) => Instruction::IfEq(r(*t)),
        Instruction::IfNe(t) => Instruction::IfNe(r(*t)),
        Instruction::IfLt(t) => Instruction::IfLt(r(*t)),
        Instruction::IfGe(t) => Instruction::IfGe(r(*t)),
        Instruction::IfGt(t) => Instruction::IfGt(r(*t)),
        Instruction::IfLe(t) => Instruction::IfLe(r(*t)),
        Instruction::IfICmpEq(t) => Instruction::IfICmpEq(r(*t)),
        Instruction::IfICmpNe(t) => Instruction::IfICmpNe(r(*t)),
        Instruction::IfICmpLt(t) => Instruction::IfICmpLt(r(*t)),
        Instruction::IfICmpGe(t) => Instruction::IfICmpGe(r(*t)),
        Instruction::IfICmpGt(t) => Instruction::IfICmpGt(r(*t)),
        Instruction::IfICmpLe(t) => Instruction::IfICmpLe(r(*t)),
        Instruction::IfACmpEq(t) => Instruction::IfACmpEq(r(*t)),
        Instruction::IfACmpNe(t) => Instruction::IfACmpNe(r(*t)),
        Instruction::IfNull(t) => Instruction::IfNull(r(*t)),
        Instruction::IfNonNull(t) => Instruction::IfNonNull(r(*t)),
        Instruction::Goto(t) => Instruction::Goto(r(*t)),
        Instruction::Jsr(t) => Instruction::Jsr(r(*t)),
        Instruction::TableSwitch {
            default,
            low,
            high,
            targets,
        } => Instruction::TableSwitch {
            default: r(*default),
            low: *low,
            high: *high,
            targets: targets.iter().map(|&t| r(t)).collect(),
        },
        Instruction::LookupSwitch { default, pairs } => Instruction::LookupSwitch {
            default: r(*default),
            pairs: pairs.iter().map(|&(k, t)| (k, r(t))).collect(),
        },
        other => other.clone(),
    }
}
