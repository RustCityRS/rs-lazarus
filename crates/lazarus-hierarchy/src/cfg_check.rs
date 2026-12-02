use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use lazarus_classfile::CodeAttribute;

/// Checks whether a method's control-flow graph is reducible using Hecht-Ullman
/// T1/T2 interval reduction over the reachable basic blocks from pc 0.
///
/// Exception handler edges are excluded from the normal-flow reducibility check
/// when `include_exceptions` is false, matching how structured `try/catch`
/// regions are lifted separately from normal control flow.
pub fn is_cfg_reducible(code: &CodeAttribute, include_exceptions: bool) -> bool {
    if code.instructions.is_empty() {
        return true;
    }

    // Collect block leader PCs
    let mut leaders: BTreeSet<u32> = BTreeSet::new();
    leaders.insert(code.instructions[0].pc);

    let pc_to_idx: HashMap<u32, usize> = code
        .instructions
        .iter()
        .enumerate()
        .map(|(i, ins)| (ins.pc, i))
        .collect();

    for (i, ins) in code.instructions.iter().enumerate() {
        let targets = ins.op.branch_targets();
        if !targets.is_empty() || !ins.op.falls_through() {
            for t in targets {
                if pc_to_idx.contains_key(&t) {
                    leaders.insert(t);
                }
            }
            if let Some(next) = code.instructions.get(i + 1) {
                leaders.insert(next.pc);
            }
        }
    }

    if include_exceptions {
        for ex in &code.exception_table {
            let h = ex.handler_pc as u32;
            if pc_to_idx.contains_key(&h) {
                leaders.insert(h);
            }
        }
    }

    let leader_list: Vec<u32> = leaders.into_iter().collect();
    let leader_to_block: BTreeMap<u32, usize> = leader_list
        .iter()
        .enumerate()
        .map(|(b, &pc)| (pc, b))
        .collect();

    let num_blocks = leader_list.len();
    let mut succs: Vec<HashSet<usize>> = vec![HashSet::new(); num_blocks];

    for (b, &start_pc) in leader_list.iter().enumerate() {
        let start_idx = pc_to_idx[&start_pc];
        let end_pc = leader_list.get(b + 1).copied().unwrap_or(u32::MAX);

        let mut last_idx = start_idx;
        while last_idx + 1 < code.instructions.len() && code.instructions[last_idx + 1].pc < end_pc
        {
            last_idx += 1;
        }

        let last = &code.instructions[last_idx];
        for t in last.op.branch_targets() {
            if let Some(&tb) = leader_to_block.get(&t) {
                succs[b].insert(tb);
            }
        }
        if last.op.falls_through()
            && let Some(next) = code.instructions.get(last_idx + 1)
            && let Some(&nb) = leader_to_block.get(&next.pc)
        {
            succs[b].insert(nb);
        }

        if include_exceptions {
            let block_end_pc = last.pc;
            for ex in &code.exception_table {
                if start_pc < ex.end_pc as u32
                    && block_end_pc >= ex.start_pc as u32
                    && let Some(&hb) = leader_to_block.get(&(ex.handler_pc as u32))
                {
                    succs[b].insert(hb);
                }
            }
        }
    }

    // Restrict to reachable blocks from block 0
    let mut reachable = vec![false; num_blocks];
    let mut queue = VecDeque::new();
    reachable[0] = true;
    queue.push_back(0usize);
    while let Some(u) = queue.pop_front() {
        for &v in &succs[u] {
            if !reachable[v] {
                reachable[v] = true;
                queue.push_back(v);
            }
        }
    }

    let mut alive: HashSet<usize> = (0..num_blocks).filter(|&b| reachable[b]).collect();
    let mut preds: Vec<HashSet<usize>> = vec![HashSet::new(); num_blocks];
    for &u in &alive {
        succs[u].retain(|v| alive.contains(v));
        for &v in &succs[u] {
            preds[v].insert(u);
        }
    }

    // Repeatedly apply T1 (remove self-loops) and T2 (collapse a node with a single predecessor)
    loop {
        let mut changed = false;

        // T1: remove self-loops
        for &u in &alive {
            if succs[u].remove(&u) {
                preds[u].remove(&u);
                changed = true;
            }
        }

        // T2: find any node v != 0 with a single predecessor u != v and merge v into u
        let candidate = alive
            .iter()
            .copied()
            .find(|&v| v != 0 && preds[v].len() == 1);

        if let Some(v) = candidate {
            let u = *preds[v].iter().next().unwrap();
            let v_succs: Vec<usize> = succs[v].iter().copied().collect();
            succs[u].remove(&v);
            for w in v_succs {
                preds[w].remove(&v);
                if w != u {
                    succs[u].insert(w);
                    preds[w].insert(u);
                }
            }
            succs[v].clear();
            preds[v].clear();
            alive.remove(&v);
            changed = true;
        }

        if !changed {
            break;
        }
    }

    alive.len() <= 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::{CodeAttribute, decode_bytecode};

    fn make_code(bytes: &[u8]) -> CodeAttribute {
        CodeAttribute {
            max_stack: 4,
            max_locals: 4,
            raw_code: bytes.to_vec(),
            instructions: decode_bytecode(bytes).unwrap(),
            exception_table: Vec::new(),
            line_numbers: Vec::new(),
            local_variables: Vec::new(),
        }
    }

    #[test]
    fn simple_loop_is_reducible() {
        // 0: iconst_0
        // 1: ifeq 7
        // 4: goto 0
        // 7: return
        let code = make_code(&[0x03, 0x99, 0x00, 0x06, 0xA7, 0xFF, 0xFC, 0xB1]);
        assert!(is_cfg_reducible(&code, false));
    }

    #[test]
    fn two_entry_loop_is_irreducible() {
        // 0: iconst_0
        // 1: ifeq 7      (jumps to block B at pc 7, or falls through to block A at pc 4)
        // 4: goto 10     (A -> jumps to B's partner at pc 10? Wait: A is pc 4, B is pc 7)
        // Actually classic two-entry loop:
        // 0: iconst_0
        // 1: ifeq 10     -> entry -> A(4) or B(10)
        // 4: iconst_0    (A)
        // 5: ifeq 10     (A -> B)
        // 8: return      (wait: 8 is return, 9 is nop, 10 is B)
        // 10: iconst_0   (B)
        // 11: ifeq 4     (B -> A)
        // 14: return
        let bytes = [
            0x03, // 0: iconst_0
            0x99, 0x00, 0x09, // 1: ifeq +9 -> 10
            0x03, // 4: iconst_0 (A)
            0x99, 0x00, 0x05, // 5: ifeq +5 -> 10
            0xB1, // 8: return
            0x00, // 9: nop
            0x03, // 10: iconst_0 (B)
            0x99, 0xFF, 0xF9, // 11: ifeq -7 -> 4
            0xB1, // 14: return
        ];
        let code = make_code(&bytes);
        assert!(!is_cfg_reducible(&code, false));
    }
}
