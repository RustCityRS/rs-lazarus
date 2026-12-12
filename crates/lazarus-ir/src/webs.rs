//! Local-variable webs: give every separately named variable its own JVM slot before lifting.
//!
//! javac reuses one local slot for unrelated variables, while the IR identifies a local only by
//! `(slot, type bucket)`. A mapping file names each *live range* with `(slot, start)`,
//! so those names can only survive if the ranges are told apart before lifting.
//!
//! A **web** is a set of definitions and uses of one slot that are connected through reaching
//! definitions. Moving a whole web to another slot cannot change what the method does, because
//! no use can observe a definition outside its own web.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use lazarus_classfile::{CodeAttribute, DecodedInstruction, Instruction};

/// One def-use component of a local slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalWeb {
    pub slot: u16,
    /// A mapping file's `start`: byte offset of the instruction following the web's first definition,
    /// or 0 for a web that includes the value present at method entry (`this` or a parameter).
    pub start: u32,
    pub is_entry: bool,
    /// Offsets of the storing instructions (`xstore`, `iinc`).
    pub defs: Vec<u32>,
    /// Offsets of the reading instructions (`xload`, `iinc`, `ret`).
    pub uses: Vec<u32>,
}

/// `(slot, reads, writes)` for instructions that touch a local.
fn local_access(op: &Instruction) -> Option<(u16, bool, bool)> {
    use Instruction as I;
    match op {
        I::ILoad(s) | I::LLoad(s) | I::FLoad(s) | I::DLoad(s) | I::ALoad(s) | I::Ret(s) => {
            Some((*s, true, false))
        }
        I::IStore(s) | I::LStore(s) | I::FStore(s) | I::DStore(s) | I::AStore(s) => {
            Some((*s, false, true))
        }
        I::IInc { index, .. } => Some((*index, true, true)),
        _ => None,
    }
}

fn set_local_slot(op: &mut Instruction, new: u16) {
    use Instruction as I;
    match op {
        I::ILoad(s)
        | I::LLoad(s)
        | I::FLoad(s)
        | I::DLoad(s)
        | I::ALoad(s)
        | I::Ret(s)
        | I::IStore(s)
        | I::LStore(s)
        | I::FStore(s)
        | I::DStore(s)
        | I::AStore(s) => *s = new,
        I::IInc { index, .. } => *index = new,
        _ => {}
    }
}

type Bits = Vec<u64>;

fn bit_set(b: &mut Bits, i: usize) {
    b[i / 64] |= 1 << (i % 64);
}

fn bit_get(b: &Bits, i: usize) -> bool {
    b[i / 64] & (1 << (i % 64)) != 0
}

/// OR `src` into the state at `to`, queueing it when that adds anything.
fn flow_into(states: &mut [Option<Bits>], queue: &mut VecDeque<usize>, to: usize, src: &Bits) {
    let changed = match &mut states[to] {
        Some(dst) => {
            let mut changed = false;
            for (d, s) in dst.iter_mut().zip(src) {
                if *s & !*d != 0 {
                    *d |= *s;
                    changed = true;
                }
            }
            changed
        }
        slot @ None => {
            *slot = Some(src.clone());
            true
        }
    };
    if changed {
        queue.push_back(to);
    }
}

fn find(parent: &mut [usize], mut x: usize) -> usize {
    while parent[x] != x {
        parent[x] = parent[parent[x]];
        x = parent[x];
    }
    x
}

/// A `jsr` subroutine: the instructions it can execute, including its `ret`s.
struct Subroutine {
    body: BTreeSet<usize>,
}

/// Webs of a method plus, per instruction index, the web its local access belongs to.
struct Analysis {
    webs: Vec<LocalWeb>,
    web_of_insn: HashMap<usize, usize>,
}

fn analyze(code: &CodeAttribute, entry_slots: &[u16]) -> Analysis {
    let insns: &[DecodedInstruction] = &code.instructions;
    let n = insns.len();
    let index_of: HashMap<u32, usize> = insns.iter().enumerate().map(|(i, x)| (x.pc, i)).collect();

    // Definition ids: first one pseudo-definition per entry slot, then every storing instruction.
    let mut def_slot: Vec<u16> = entry_slots.to_vec();
    let mut def_insn: Vec<Option<usize>> = vec![None; entry_slots.len()];
    let mut def_of_insn: HashMap<usize, usize> = HashMap::new();
    for (i, ins) in insns.iter().enumerate() {
        if let Some((slot, _, true)) = local_access(&ins.op) {
            def_of_insn.insert(i, def_slot.len());
            def_slot.push(slot);
            def_insn.push(Some(i));
        }
    }
    let words = def_slot.len().div_ceil(64).max(1);
    let mut slot_mask: HashMap<u16, Bits> = HashMap::new();
    for (d, &slot) in def_slot.iter().enumerate() {
        bit_set(slot_mask.entry(slot).or_insert_with(|| vec![0; words]), d);
    }

    // jsr subroutines, and which `jsr`s return through each `ret`
    let mut subroutines: BTreeMap<usize, Subroutine> = BTreeMap::new();
    for ins in insns {
        let Instruction::Jsr(target) = ins.op else {
            continue;
        };
        let Some(&entry) = index_of.get(&target) else {
            continue;
        };
        subroutines.entry(entry).or_insert_with(|| {
            let mut body = BTreeSet::from([entry]);
            let mut todo = vec![entry];
            while let Some(i) = todo.pop() {
                let op = &insns[i].op;
                if matches!(op, Instruction::Ret(_)) {
                    continue;
                }
                let mut next: Vec<usize> = op
                    .branch_targets()
                    .iter()
                    .filter_map(|t| index_of.get(t).copied())
                    .collect();
                if op.falls_through() && i + 1 < n {
                    next.push(i + 1);
                }
                for j in next {
                    if body.insert(j) {
                        todo.push(j);
                    }
                }
            }
            Subroutine { body }
        });
    }

    // Reaching definitions at the entry of every instruction
    let mut states: Vec<Option<Bits>> = vec![None; n];
    let mut queue = VecDeque::new();
    let mut entry_state = vec![0u64; words];
    for d in 0..entry_slots.len() {
        bit_set(&mut entry_state, d);
    }
    if n > 0 {
        flow_into(&mut states, &mut queue, 0, &entry_state);
    }

    let transfer = |i: usize, before: &Bits| -> Bits {
        let mut after = before.clone();
        if let Some(&d) = def_of_insn.get(&i) {
            if let Some(mask) = slot_mask.get(&def_slot[d]) {
                for (a, m) in after.iter_mut().zip(mask) {
                    *a &= !*m;
                }
            }
            bit_set(&mut after, d);
        }
        after
    };

    while let Some(i) = queue.pop_front() {
        let Some(before) = states[i].clone() else {
            continue;
        };
        let after = transfer(i, &before);
        let ins = &insns[i];

        // A handler is entered with the locals as they were before the throwing instruction;
        // stores cannot throw, so their effect reaches it through the next protected one.
        for ex in &code.exception_table {
            if ins.pc >= u32::from(ex.start_pc)
                && ins.pc < u32::from(ex.end_pc)
                && let Some(&h) = index_of.get(&u32::from(ex.handler_pc))
            {
                flow_into(&mut states, &mut queue, h, &before);
            }
        }

        match ins.op {
            Instruction::Ret(_) => {
                // Return to each caller: slots the subroutine writes come from here, all
                // others keep the value they had at that particular `jsr`.
                for (&entry, sub) in &subroutines {
                    if !sub.body.contains(&i) {
                        continue;
                    }
                    let mut written = vec![0u64; words];
                    for j in &sub.body {
                        if let Some(&d) = def_of_insn.get(j)
                            && let Some(mask) = slot_mask.get(&def_slot[d])
                        {
                            for (w, m) in written.iter_mut().zip(mask) {
                                *w |= *m;
                            }
                        }
                    }
                    for (c, caller) in insns.iter().enumerate() {
                        let Instruction::Jsr(target) = caller.op else {
                            continue;
                        };
                        if index_of.get(&target) != Some(&entry) || c + 1 >= n {
                            continue;
                        }
                        let Some(at_call) = states[c].clone() else {
                            continue;
                        };
                        let merged: Bits = (0..words)
                            .map(|w| (after[w] & written[w]) | (at_call[w] & !written[w]))
                            .collect();
                        flow_into(&mut states, &mut queue, c + 1, &merged);
                    }
                }
            }
            Instruction::Jsr(target) => {
                if let Some(&t) = index_of.get(&target) {
                    flow_into(&mut states, &mut queue, t, &after);
                    // The state at this call changed: revisit the subroutine's `ret`s.
                    if let Some(sub) = subroutines.get(&t) {
                        for &r in &sub.body {
                            if matches!(insns[r].op, Instruction::Ret(_)) && states[r].is_some() {
                                queue.push_back(r);
                            }
                        }
                    }
                }
            }
            ref op => {
                for target in op.branch_targets() {
                    if let Some(&t) = index_of.get(&target) {
                        flow_into(&mut states, &mut queue, t, &after);
                    }
                }
                if op.falls_through() && i + 1 < n {
                    flow_into(&mut states, &mut queue, i + 1, &after);
                }
            }
        }
    }

    // Union every definition that can reach the same use
    let mut parent: Vec<usize> = (0..def_slot.len()).collect();
    let mut use_def: Vec<(usize, usize)> = Vec::new(); // (instruction, one reaching def)
    for (i, ins) in insns.iter().enumerate() {
        let Some((slot, true, writes)) = local_access(&ins.op) else {
            continue;
        };
        let Some(state) = &states[i] else {
            continue;
        };
        let mut first: Option<usize> = None;
        for (d, &defined_slot) in def_slot.iter().enumerate() {
            if defined_slot != slot || !bit_get(state, d) {
                continue;
            }
            match first {
                None => first = Some(d),
                Some(f) => {
                    let (a, b) = (find(&mut parent, f), find(&mut parent, d));
                    if a != b {
                        parent[b] = a;
                    }
                }
            }
        }
        // `iinc` reads and writes the same variable
        if writes && let Some(&own) = def_of_insn.get(&i) {
            match first {
                None => first = Some(own),
                Some(f) => {
                    let (a, b) = (find(&mut parent, f), find(&mut parent, own));
                    if a != b {
                        parent[b] = a;
                    }
                }
            }
        }
        if let Some(f) = first {
            use_def.push((i, f));
        }
    }

    let mut web_of_root: BTreeMap<usize, usize> = BTreeMap::new();
    let mut webs: Vec<LocalWeb> = Vec::new();
    let mut web_of_insn: HashMap<usize, usize> = HashMap::new();
    for d in 0..def_slot.len() {
        let root = find(&mut parent, d);
        let w = *web_of_root.entry(root).or_insert_with(|| {
            webs.push(LocalWeb {
                slot: def_slot[d],
                start: u32::MAX,
                is_entry: false,
                defs: Vec::new(),
                uses: Vec::new(),
            });
            webs.len() - 1
        });
        match def_insn[d] {
            None => webs[w].is_entry = true,
            Some(i) => {
                webs[w].defs.push(insns[i].pc);
                webs[w].start = webs[w].start.min(insns[i].pc + insns[i].len);
                web_of_insn.insert(i, w);
            }
        }
    }
    for (i, d) in use_def {
        let w = web_of_root[&find(&mut parent, d)];
        webs[w].uses.push(insns[i].pc);
        web_of_insn.insert(i, w);
    }
    for web in &mut webs {
        if web.is_entry {
            web.start = 0;
        }
        web.defs.sort_unstable();
        web.uses.sort_unstable();
        web.uses.dedup();
    }
    Analysis { webs, web_of_insn }
}

/// The local webs of `code`. `entry_slots` are the slots holding `this` and the parameters.
pub fn local_webs(code: &CodeAttribute, entry_slots: &[u16]) -> Vec<LocalWeb> {
    analyze(code, entry_slots).webs
}

/// Rewrite `code` so that webs with different mapped names no longer share a slot.
///
/// `web_names` is keyed by `(slot, lv-start-offset)`. Webs of one slot that carry the same name
/// stay together, as do parameter-slot webs named like their parameter, and unnamed webs are left
/// where they are. Returns the rewritten code and the name that belongs to each resulting slot.
pub fn split_locals_by_name(
    code: &CodeAttribute,
    entry_slots: &[u16],
    param_names: &BTreeMap<u16, String>,
    web_names: &BTreeMap<(u16, u32), String>,
) -> (CodeAttribute, BTreeMap<u16, String>) {
    let analysis = analyze(code, entry_slots);
    let mut slot_names: BTreeMap<u16, String> = BTreeMap::new();
    for &slot in entry_slots {
        if let Some(name) = param_names.get(&slot) {
            slot_names.insert(slot, name.clone());
        }
    }

    let mut order: Vec<usize> = (0..analysis.webs.len()).collect();
    order.sort_by_key(|&w| (analysis.webs[w].slot, analysis.webs[w].start));

    let mut next_free = code
        .instructions
        .iter()
        .filter_map(|i| local_access(&i.op).map(|(s, _, _)| s))
        .chain(entry_slots.iter().copied())
        .max()
        .map_or(0, |s| s.saturating_add(2))
        .max(code.max_locals);

    let mut slot_for_name: HashMap<(u16, &str), u16> = HashMap::new();
    let mut web_slot: Vec<u16> = analysis.webs.iter().map(|w| w.slot).collect();
    for w in order {
        let web = &analysis.webs[w];
        if web.is_entry {
            continue;
        }
        let Some(name) = web_names.get(&(web.slot, web.start)) else {
            continue;
        };
        if entry_slots.contains(&web.slot) && param_names.get(&web.slot) == Some(name) {
            continue;
        }
        let target = match slot_for_name.get(&(web.slot, name.as_str())) {
            Some(&s) => s,
            None => {
                // The first name seen in an ordinary slot keeps that slot.
                let s = if !entry_slots.contains(&web.slot) && !slot_names.contains_key(&web.slot) {
                    web.slot
                } else {
                    let s = next_free;
                    next_free = next_free.saturating_add(1);
                    s
                };
                slot_for_name.insert((web.slot, name.as_str()), s);
                slot_names.insert(s, name.clone());
                s
            }
        };
        web_slot[w] = target;
    }

    let mut out = code.clone();
    for (i, ins) in out.instructions.iter_mut().enumerate() {
        if let Some(&w) = analysis.web_of_insn.get(&i) {
            set_local_slot(&mut ins.op, web_slot[w]);
        }
    }
    out.max_locals = next_free;
    (out, slot_names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lazarus_classfile::ExceptionEntry;

    fn code(ops: Vec<Instruction>, exception_table: Vec<ExceptionEntry>) -> CodeAttribute {
        CodeAttribute {
            max_stack: 4,
            max_locals: 3,
            raw_code: Vec::new(),
            // one byte per instruction keeps pc == index
            instructions: ops
                .into_iter()
                .enumerate()
                .map(|(i, op)| DecodedInstruction {
                    pc: i as u32,
                    len: 1,
                    op,
                })
                .collect(),
            exception_table,
            line_numbers: Vec::new(),
            local_variables: Vec::new(),
        }
    }

    #[test]
    fn reused_slot_gets_one_slot_per_name() {
        use Instruction as I;
        // x = 0; use(x); y = 0; use(y)   -- both in slot 1
        let c = code(
            vec![
                I::IConst(0),
                I::IStore(1),
                I::ILoad(1),
                I::Pop,
                I::IConst(0),
                I::IStore(1),
                I::ILoad(1),
                I::IReturn,
            ],
            Vec::new(),
        );
        let names = BTreeMap::from([((1u16, 2u32), "x".to_string()), ((1, 6), "y".to_string())]);
        let (out, slots) = split_locals_by_name(&c, &[], &BTreeMap::new(), &names);
        assert_eq!(out.instructions[2].op, I::ILoad(1));
        let I::IStore(y) = out.instructions[5].op else {
            panic!()
        };
        assert_ne!(y, 1);
        assert_eq!(out.instructions[6].op, I::ILoad(y));
        assert_eq!(slots[&1], "x");
        assert_eq!(slots[&y], "y");
    }

    #[test]
    fn definitions_that_meet_at_a_use_stay_together() {
        use Instruction as I;
        // a = 0; if (..) a = 1; return a   -- two defs, one variable even if the map disagrees
        let c = code(
            vec![
                I::IConst(0),
                I::IStore(1),
                I::IConst(0),
                I::IfEq(6),
                I::IConst(1),
                I::IStore(1),
                I::ILoad(1),
                I::IReturn,
            ],
            Vec::new(),
        );
        let names = BTreeMap::from([((1u16, 2u32), "a".to_string()), ((1, 6), "b".to_string())]);
        let (out, _) = split_locals_by_name(&c, &[], &BTreeMap::new(), &names);
        assert_eq!(out.instructions[1].op, I::IStore(1));
        assert_eq!(out.instructions[5].op, I::IStore(1));
        assert_eq!(local_webs(&c, &[]).len(), 1);
    }

    #[test]
    fn parameter_slot_reused_under_another_name_is_moved_out() {
        use Instruction as I;
        // use(p0); p0slot = 0; use(tmp)
        let c = code(
            vec![
                I::ILoad(0),
                I::Pop,
                I::IConst(0),
                I::IStore(0),
                I::ILoad(0),
                I::IReturn,
            ],
            Vec::new(),
        );
        let params = BTreeMap::from([(0u16, "dummy".to_string())]);
        let names = BTreeMap::from([((0u16, 4u32), "tmp".to_string())]);
        let (out, slots) = split_locals_by_name(&c, &[0], &params, &names);
        assert_eq!(out.instructions[0].op, I::ILoad(0));
        let I::IStore(t) = out.instructions[3].op else {
            panic!()
        };
        assert_ne!(t, 0);
        assert_eq!(slots[&t], "tmp");
        assert_eq!(slots[&0], "dummy");
    }

    #[test]
    fn exception_handler_sees_every_definition_in_the_protected_range() {
        use Instruction as I;
        // v = 0; try { v = 1; } catch { return v }  -- the handler may observe either def
        let c = code(
            vec![
                I::IConst(0),
                I::IStore(1),
                I::IConst(1),
                I::IStore(1),
                I::Return,
                I::Pop,
                I::ILoad(1),
                I::IReturn,
            ],
            // the protected range includes an instruction after the second store, which can still throw
            vec![ExceptionEntry {
                start_pc: 2,
                end_pc: 5,
                handler_pc: 5,
                catch_type: None,
            }],
        );
        let webs = local_webs(&c, &[]);
        assert_eq!(webs.len(), 1);
        assert_eq!(webs[0].defs, vec![1, 3]);
    }
}
