use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

use lazarus_classfile::{
    ClassFile, CodeAttribute, ConstantPoolEntry, Instruction, MemberRef, MethodInfo,
    class_name_from_type_entry, parse_field_descriptor, parse_method_descriptor,
};

use crate::jsr::inline_jsr_ret;
use crate::types::{
    ArrayElemType, BinOp, BlockExceptionEdge, ClassHierarchy, CmpOp, InvokeKind, IrBlock,
    IrCondition, IrExpr, IrMethod, IrParam, IrStmt, IrTerminator, IrType, LocalVar, Result,
    StackReg, TypeBucket, UnOp,
};
use crate::webs::split_locals_by_name;

/// Mapped names for a method's parameters and local variables.
#[derive(Debug, Clone, Copy)]
pub struct LocalNames<'a> {
    /// Parameter names by JVM slot.
    pub params: &'a BTreeMap<u16, String>,
    /// Local variable names by `(slot, start)`, as in the `local` rows of a mapping file.
    pub webs: &'a BTreeMap<(u16, u32), String>,
}

/// Lift a JVM method into typed register IR.
pub fn lift_method(
    cf: &ClassFile,
    method: &MethodInfo,
    internal_classes: &BTreeSet<String>,
    hierarchy: &ClassHierarchy,
) -> Result<IrMethod> {
    lift_method_named(cf, method, internal_classes, hierarchy, None)
}

/// [`lift_method`], keeping differently named variables apart even where they share a JVM slot.
pub fn lift_method_named(
    cf: &ClassFile,
    method: &MethodInfo,
    internal_classes: &BTreeSet<String>,
    hierarchy: &ClassHierarchy,
    names: Option<LocalNames<'_>>,
) -> Result<IrMethod> {
    let md = parse_method_descriptor(&method.descriptor)?;
    let is_static = method.access_flags.is_static();

    let mut params = Vec::new();
    let mut param_slot: u16 = if is_static { 0 } else { 1 };
    for ft in &md.params {
        let ir_ty = IrType::from_field_type(ft);
        params.push(IrParam {
            slot: param_slot,
            field_type: ft.clone(),
            ir_type: ir_ty,
        });
        param_slot += ft.slot_size() as u16;
    }

    let Some(raw_code) = &method.code else {
        return Ok(IrMethod {
            class_name: cf.this_class.clone(),
            method_name: method.name.clone(),
            descriptor: method.descriptor.clone(),
            is_static,
            params,
            return_type: md.ret,
            blocks: Vec::new(),
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        });
    };

    // Separate differently named webs first: the offsets in a mapping refer to the original
    // bytecode, before `jsr` inlining copies and renumbers instructions.
    let mut slot_names = BTreeMap::new();
    let named_code;
    let raw_code = match names {
        Some(names) if !names.webs.is_empty() => {
            let mut entry_slots: Vec<u16> = params.iter().map(|p| p.slot).collect();
            if !is_static {
                entry_slots.insert(0, 0);
            }
            let (code, by_slot) =
                split_locals_by_name(raw_code, &entry_slots, names.params, names.webs);
            slot_names = by_slot;
            named_code = code;
            &named_code
        }
        _ => raw_code,
    };

    let code = inline_jsr_ret(raw_code);
    if code.instructions.is_empty() {
        return Ok(IrMethod {
            class_name: cf.this_class.clone(),
            method_name: method.name.clone(),
            descriptor: method.descriptor.clone(),
            is_static,
            params,
            return_type: md.ret,
            blocks: Vec::new(),
            locals: BTreeMap::new(),
            stack_regs: BTreeMap::new(),
            slot_names: BTreeMap::new(),
            slot_origins: BTreeMap::new(),
        });
    }

    // 1. Partition instructions into basic blocks (aligned to branch targets & exception boundaries)
    let (block_ranges, pc_to_block) = build_basic_blocks(&code);
    let num_blocks = block_ranges.len();

    // Precompute exception edges per block
    let mut block_ex_edges: Vec<Vec<BlockExceptionEdge>> = vec![Vec::new(); num_blocks];
    let mut handler_blocks: BTreeMap<u32, Option<String>> = BTreeMap::new();
    for ex in &code.exception_table {
        if let Some(&hb) = pc_to_block.get(&(ex.handler_pc as u32)) {
            handler_blocks
                .entry(hb)
                .and_modify(|existing| {
                    if existing.is_none() || ex.catch_type.is_none() {
                        *existing = None;
                    } else if let (Some(a), Some(b)) = (existing.as_ref(), ex.catch_type.as_ref()) {
                        *existing = Some(hierarchy.lca(a, b));
                    }
                })
                .or_insert_with(|| ex.catch_type.clone());
        }
    }

    for (b_idx, &(start_i, end_i)) in block_ranges.iter().enumerate() {
        let b_start_pc = code.instructions[start_i].pc;
        let b_last_pc = code.instructions[end_i - 1].pc;
        for ex in &code.exception_table {
            let ex_start = ex.start_pc as u32;
            let ex_end = ex.end_pc as u32;
            if b_start_pc < ex_end
                && b_last_pc >= ex_start
                && let Some(&hb) = pc_to_block.get(&(ex.handler_pc as u32))
            {
                let edge = BlockExceptionEdge {
                    catch_type: ex.catch_type.clone(),
                    handler_block: hb,
                };
                if !block_ex_edges[b_idx].contains(&edge) {
                    block_ex_edges[b_idx].push(edge);
                }
            }
        }
    }

    // 2. Fixed-point abstract stack & local type inference across reachable basic blocks
    let mut entry_stacks: Vec<Option<Vec<IrType>>> = vec![None; num_blocks];
    let mut entry_locals: Vec<BTreeMap<LocalVar, IrType>> = vec![BTreeMap::new(); num_blocks];

    let mut init_locals: BTreeMap<LocalVar, IrType> = BTreeMap::new();
    if !is_static {
        init_locals.insert(
            LocalVar {
                slot: 0,
                bucket: TypeBucket::Ref,
            },
            IrType::Ref(cf.this_class.clone()),
        );
    }
    for p in &params {
        init_locals.insert(
            LocalVar {
                slot: p.slot,
                bucket: p.ir_type.bucket(),
            },
            p.ir_type.clone(),
        );
    }

    entry_stacks[0] = Some(Vec::new());
    entry_locals[0] = init_locals.clone();

    let mut worklist: VecDeque<usize> = VecDeque::new();
    let mut in_worklist = vec![false; num_blocks];
    worklist.push_back(0);
    in_worklist[0] = true;

    while let Some(b_idx) = worklist.pop_front() {
        in_worklist[b_idx] = false;
        let Some(mut stack) = entry_stacks[b_idx].clone() else {
            continue;
        };
        let mut locals = entry_locals[b_idx].clone();
        let (start_i, end_i) = block_ranges[b_idx];

        // Propagate exception edges from this reachable block's entry locals
        for edge in &block_ex_edges[b_idx] {
            let hb = edge.handler_block as usize;
            let ex_ty = IrType::Ref(
                edge.catch_type
                    .clone()
                    .unwrap_or_else(|| "java/lang/Throwable".to_string()),
            );
            let mut changed = merge_stack(&mut entry_stacks[hb], &[ex_ty], hierarchy);
            changed |= merge_locals(&mut entry_locals[hb], &locals, hierarchy);
            if changed && !in_worklist[hb] {
                in_worklist[hb] = true;
                worklist.push_back(hb);
            }
        }

        for idx in start_i..end_i {
            let ins = &code.instructions[idx];
            simulate_type_step(cf, ins.pc, &ins.op, &mut stack, &mut locals, hierarchy);

            // Also propagate mid-block local updates into exception handlers
            if !block_ex_edges[b_idx].is_empty() {
                for edge in &block_ex_edges[b_idx] {
                    let hb = edge.handler_block as usize;
                    let ex_ty = IrType::Ref(
                        edge.catch_type
                            .clone()
                            .unwrap_or_else(|| "java/lang/Throwable".to_string()),
                    );
                    let mut changed = merge_stack(&mut entry_stacks[hb], &[ex_ty], hierarchy);
                    changed |= merge_locals(&mut entry_locals[hb], &locals, hierarchy);
                    if changed && !in_worklist[hb] {
                        in_worklist[hb] = true;
                        worklist.push_back(hb);
                    }
                }
            }
        }

        // Propagate to normal CFG successors
        let last = &code.instructions[end_i - 1];
        let mut succ_blocks = Vec::new();
        for t in last.op.branch_targets() {
            if let Some(&sb) = pc_to_block.get(&t) {
                succ_blocks.push(sb as usize);
            }
        }
        if last.op.falls_through()
            && let Some(next) = code.instructions.get(end_i)
            && let Some(&sb) = pc_to_block.get(&next.pc)
        {
            succ_blocks.push(sb as usize);
        }

        for sb in succ_blocks {
            let mut changed = merge_stack(&mut entry_stacks[sb], &stack, hierarchy);
            changed |= merge_locals(&mut entry_locals[sb], &locals, hierarchy);
            if changed && !in_worklist[sb] {
                in_worklist[sb] = true;
                worklist.push_back(sb);
            }
        }
    }

    // 3. Lift every reachable basic block into typed IR statements & terminators
    let mut ir_blocks = Vec::new();
    let mut all_locals: BTreeMap<LocalVar, IrType> = BTreeMap::new();
    let mut stack_regs: BTreeMap<StackReg, IrType> = BTreeMap::new();
    let mut next_temp_id = 0u32;

    for (b_idx, &(start_i, end_i)) in block_ranges.iter().enumerate() {
        let Some(entry_stack_tys) = &entry_stacks[b_idx] else {
            // Unreachable block (e.g. dead original jsr subroutine or dead obfuscator code)
            continue;
        };

        let is_handler_entry = handler_blocks.contains_key(&(b_idx as u32));
        let handler_catch_type = handler_blocks.get(&(b_idx as u32)).cloned().flatten();

        // Record cross-block stack register types
        let mut sym_stack: Vec<IrExpr> = Vec::with_capacity(entry_stack_tys.len());
        for (slot, ty) in entry_stack_tys.iter().enumerate() {
            let reg_ty = normalize_storage_type(ty);
            let reg = StackReg {
                slot: slot as u16,
                bucket: reg_ty.bucket(),
            };
            stack_regs
                .entry(reg)
                .and_modify(|cur| *cur = IrType::join(cur, &reg_ty, hierarchy))
                .or_insert_with(|| reg_ty.clone());
            sym_stack.push(IrExpr::StackReg(reg, reg_ty));
        }

        let mut cur_locals = entry_locals[b_idx].clone();
        let mut stmts: Vec<IrStmt> = Vec::new();
        let mut terminator: Option<IrTerminator> = None;

        for idx in start_i..end_i {
            let ins = &code.instructions[idx];
            if let Some(term) = lift_instruction(
                cf,
                is_static,
                internal_classes,
                hierarchy,
                ins.pc,
                &ins.op,
                &pc_to_block,
                code.instructions.get(idx + 1).map(|n| n.pc),
                &mut sym_stack,
                &mut cur_locals,
                &mut all_locals,
                &mut stack_regs,
                &mut next_temp_id,
                &mut stmts,
            )? {
                terminator = Some(term);
            }
        }

        // Handle fallthrough at end of block
        let final_term = match terminator {
            Some(t) => t,
            None => {
                if let Some(next) = code.instructions.get(end_i)
                    && let Some(&nb) = pc_to_block.get(&next.pc)
                {
                    flush_stack_to_regs(&mut sym_stack, &mut stmts, &mut stack_regs, hierarchy);
                    IrTerminator::Goto(nb)
                } else {
                    IrTerminator::Unreachable
                }
            }
        };

        ir_blocks.push(IrBlock {
            id: b_idx as u32,
            start_pc: code.instructions[start_i].pc,
            stmts,
            terminator: final_term,
            exception_edges: block_ex_edges[b_idx].clone(),
            is_handler_entry,
            handler_catch_type,
        });
    }

    // Remove parameter locals & `this` from the declared locals table (they are function params)
    if !is_static {
        all_locals.remove(&LocalVar {
            slot: 0,
            bucket: TypeBucket::Ref,
        });
    }
    for p in &params {
        all_locals.remove(&LocalVar {
            slot: p.slot,
            bucket: p.ir_type.bucket(),
        });
    }

    Ok(IrMethod {
        class_name: cf.this_class.clone(),
        method_name: method.name.clone(),
        descriptor: method.descriptor.clone(),
        is_static,
        params,
        return_type: md.ret,
        blocks: ir_blocks,
        locals: all_locals,
        stack_regs,
        slot_names,
        slot_origins: BTreeMap::new(),
    })
}

fn build_basic_blocks(code: &CodeAttribute) -> (Vec<(usize, usize)>, HashMap<u32, u32>) {
    let pc_to_idx: HashMap<u32, usize> = code
        .instructions
        .iter()
        .enumerate()
        .map(|(i, ins)| (ins.pc, i))
        .collect();

    let mut leaders: BTreeSet<usize> = BTreeSet::new();
    leaders.insert(0);

    for (i, ins) in code.instructions.iter().enumerate() {
        let targets = ins.op.branch_targets();
        if !targets.is_empty() || !ins.op.falls_through() {
            for t in targets {
                if let Some(&ti) = pc_to_idx.get(&t) {
                    leaders.insert(ti);
                }
            }
            if i + 1 < code.instructions.len() {
                leaders.insert(i + 1);
            }
        }
    }

    for ex in &code.exception_table {
        if let Some(&hi) = pc_to_idx.get(&(ex.handler_pc as u32)) {
            leaders.insert(hi);
        }
        if let Some(&si) = pc_to_idx.get(&(ex.start_pc as u32)) {
            leaders.insert(si);
        }
        if let Some(&ei) = pc_to_idx.get(&(ex.end_pc as u32)) {
            leaders.insert(ei);
        }
    }

    let leader_vec: Vec<usize> = leaders.into_iter().collect();
    let mut ranges = Vec::with_capacity(leader_vec.len());
    let mut pc_to_block = HashMap::with_capacity(leader_vec.len());

    for (b_idx, &start_i) in leader_vec.iter().enumerate() {
        let end_i = leader_vec
            .get(b_idx + 1)
            .copied()
            .unwrap_or(code.instructions.len());
        ranges.push((start_i, end_i));
        pc_to_block.insert(code.instructions[start_i].pc, b_idx as u32);
    }

    (ranges, pc_to_block)
}

pub(crate) fn normalize_storage_type(ty: &IrType) -> IrType {
    match ty {
        IrType::Uninitialized { class, .. } => IrType::Ref(class.clone()),
        IrType::Null | IrType::Void => IrType::Ref("java/lang/Object".to_string()),
        other => other.clone(),
    }
}

fn merge_stack(dst: &mut Option<Vec<IrType>>, src: &[IrType], hierarchy: &ClassHierarchy) -> bool {
    match dst {
        None => {
            *dst = Some(src.to_vec());
            true
        }
        Some(existing) => {
            let mut changed = false;
            if existing.len() != src.len() {
                // Keep the shorter/matching prefix if obfuscator has dead mismatched paths
                let min_len = existing.len().min(src.len());
                if existing.len() > min_len {
                    existing.truncate(min_len);
                    changed = true;
                }
            }
            for (e, s) in existing.iter_mut().zip(src.iter()) {
                let joined = IrType::join(e, s, hierarchy);
                if &joined != e {
                    *e = joined;
                    changed = true;
                }
            }
            changed
        }
    }
}

fn merge_locals(
    dst: &mut BTreeMap<LocalVar, IrType>,
    src: &BTreeMap<LocalVar, IrType>,
    hierarchy: &ClassHierarchy,
) -> bool {
    let mut changed = false;
    for (k, v) in src {
        match dst.get_mut(k) {
            None => {
                dst.insert(*k, v.clone());
                changed = true;
            }
            Some(existing) => {
                let joined = IrType::join(existing, v, hierarchy);
                if &joined != existing {
                    *existing = joined;
                    changed = true;
                }
            }
        }
    }
    changed
}

fn pop_ty(stack: &mut Vec<IrType>) -> IrType {
    stack.pop().unwrap_or(IrType::Int)
}

fn simulate_type_step(
    cf: &ClassFile,
    pc: u32,
    op: &Instruction,
    stack: &mut Vec<IrType>,
    locals: &mut BTreeMap<LocalVar, IrType>,
    hierarchy: &ClassHierarchy,
) {
    match op {
        Instruction::Nop
        | Instruction::IInc { .. }
        | Instruction::Goto(_)
        | Instruction::Ret(_) => {}
        Instruction::AConstNull => stack.push(IrType::Null),
        Instruction::IConst(_) | Instruction::Bipush(_) | Instruction::Sipush(_) => {
            stack.push(IrType::Int);
        }
        Instruction::LConst(_) => stack.push(IrType::Long),
        Instruction::FConst(_) => stack.push(IrType::Float),
        Instruction::DConst(_) => stack.push(IrType::Double),
        Instruction::Ldc(idx) | Instruction::Ldc2W(idx) => {
            let ty = match cf.constant_pool.get(*idx) {
                Some(ConstantPoolEntry::Integer(_)) => IrType::Int,
                Some(ConstantPoolEntry::Float(_)) => IrType::Float,
                Some(ConstantPoolEntry::Long(_)) => IrType::Long,
                Some(ConstantPoolEntry::Double(_)) => IrType::Double,
                Some(ConstantPoolEntry::String { .. }) => IrType::Ref("java/lang/String".into()),
                Some(ConstantPoolEntry::Class { .. }) => IrType::Ref("java/lang/Class".into()),
                _ => IrType::Ref("java/lang/Object".into()),
            };
            stack.push(ty);
        }
        Instruction::ILoad(_) => stack.push(IrType::Int),
        Instruction::LLoad(_) => stack.push(IrType::Long),
        Instruction::FLoad(_) => stack.push(IrType::Float),
        Instruction::DLoad(_) => stack.push(IrType::Double),
        Instruction::ALoad(slot) => {
            let ty = locals
                .get(&LocalVar {
                    slot: *slot,
                    bucket: TypeBucket::Ref,
                })
                .cloned()
                .unwrap_or_else(|| IrType::Ref("java/lang/Object".into()));
            stack.push(ty);
        }
        Instruction::IALoad | Instruction::BALoad | Instruction::CALoad | Instruction::SALoad => {
            pop_ty(stack);
            pop_ty(stack);
            stack.push(IrType::Int);
        }
        Instruction::LALoad => {
            pop_ty(stack);
            pop_ty(stack);
            stack.push(IrType::Long);
        }
        Instruction::FALoad => {
            pop_ty(stack);
            pop_ty(stack);
            stack.push(IrType::Float);
        }
        Instruction::DALoad => {
            pop_ty(stack);
            pop_ty(stack);
            stack.push(IrType::Double);
        }
        Instruction::AALoad => {
            pop_ty(stack);
            let arr_ty = pop_ty(stack);
            let elem_ty = match arr_ty {
                IrType::Array(inner) => inner.to_ir_type(),
                _ => IrType::Ref("java/lang/Object".into()),
            };
            stack.push(elem_ty);
        }
        Instruction::IStore(slot) => {
            pop_ty(stack);
            locals.insert(
                LocalVar {
                    slot: *slot,
                    bucket: TypeBucket::Int,
                },
                IrType::Int,
            );
        }
        Instruction::LStore(slot) => {
            pop_ty(stack);
            locals.insert(
                LocalVar {
                    slot: *slot,
                    bucket: TypeBucket::Long,
                },
                IrType::Long,
            );
        }
        Instruction::FStore(slot) => {
            pop_ty(stack);
            locals.insert(
                LocalVar {
                    slot: *slot,
                    bucket: TypeBucket::Float,
                },
                IrType::Float,
            );
        }
        Instruction::DStore(slot) => {
            pop_ty(stack);
            locals.insert(
                LocalVar {
                    slot: *slot,
                    bucket: TypeBucket::Double,
                },
                IrType::Double,
            );
        }
        Instruction::AStore(slot) => {
            let ty = pop_ty(stack);
            locals.insert(
                LocalVar {
                    slot: *slot,
                    bucket: TypeBucket::Ref,
                },
                ty,
            );
        }
        Instruction::IAStore
        | Instruction::LAStore
        | Instruction::FAStore
        | Instruction::DAStore
        | Instruction::AAStore
        | Instruction::BAStore
        | Instruction::CAStore
        | Instruction::SAStore => {
            pop_ty(stack);
            pop_ty(stack);
            pop_ty(stack);
        }
        Instruction::Pop => {
            pop_ty(stack);
        }
        Instruction::Pop2 => {
            let v1 = pop_ty(stack);
            if !v1.is_category2() {
                pop_ty(stack);
            }
        }
        Instruction::Dup => {
            let v = pop_ty(stack);
            stack.push(v.clone());
            stack.push(v);
        }
        Instruction::DupX1 => {
            let v1 = pop_ty(stack);
            let v2 = pop_ty(stack);
            stack.push(v1.clone());
            stack.push(v2);
            stack.push(v1);
        }
        Instruction::DupX2 => {
            let v1 = pop_ty(stack);
            let v2 = pop_ty(stack);
            if v2.is_category2() {
                stack.push(v1.clone());
                stack.push(v2);
                stack.push(v1);
            } else {
                let v3 = pop_ty(stack);
                stack.push(v1.clone());
                stack.push(v3);
                stack.push(v2);
                stack.push(v1);
            }
        }
        Instruction::Dup2 => {
            let v1 = pop_ty(stack);
            if v1.is_category2() {
                stack.push(v1.clone());
                stack.push(v1);
            } else {
                let v2 = pop_ty(stack);
                stack.push(v2.clone());
                stack.push(v1.clone());
                stack.push(v2);
                stack.push(v1);
            }
        }
        Instruction::Dup2X1 => {
            let v1 = pop_ty(stack);
            if v1.is_category2() {
                let v2 = pop_ty(stack);
                stack.push(v1.clone());
                stack.push(v2);
                stack.push(v1);
            } else {
                let v2 = pop_ty(stack);
                let v3 = pop_ty(stack);
                stack.push(v2.clone());
                stack.push(v1.clone());
                stack.push(v3);
                stack.push(v2);
                stack.push(v1);
            }
        }
        Instruction::Dup2X2 => {
            let v1 = pop_ty(stack);
            if v1.is_category2() {
                let v2 = pop_ty(stack);
                if v2.is_category2() {
                    stack.push(v1.clone());
                    stack.push(v2);
                    stack.push(v1);
                } else {
                    let v3 = pop_ty(stack);
                    stack.push(v1.clone());
                    stack.push(v3);
                    stack.push(v2);
                    stack.push(v1);
                }
            } else {
                let v2 = pop_ty(stack);
                let v3 = pop_ty(stack);
                if v3.is_category2() {
                    stack.push(v2.clone());
                    stack.push(v1.clone());
                    stack.push(v3);
                    stack.push(v2);
                    stack.push(v1);
                } else {
                    let v4 = pop_ty(stack);
                    stack.push(v2.clone());
                    stack.push(v1.clone());
                    stack.push(v4);
                    stack.push(v3);
                    stack.push(v2);
                    stack.push(v1);
                }
            }
        }
        Instruction::Swap => {
            let v1 = pop_ty(stack);
            let v2 = pop_ty(stack);
            stack.push(v1);
            stack.push(v2);
        }
        Instruction::IAdd
        | Instruction::ISub
        | Instruction::IMul
        | Instruction::IDiv
        | Instruction::IRem
        | Instruction::IShl
        | Instruction::IShr
        | Instruction::IUShr
        | Instruction::IAnd
        | Instruction::IOr
        | Instruction::IXor
        | Instruction::LCmp
        | Instruction::FCmpL
        | Instruction::FCmpG
        | Instruction::DCmpL
        | Instruction::DCmpG => {
            pop_ty(stack);
            pop_ty(stack);
            stack.push(IrType::Int);
        }
        Instruction::LAdd
        | Instruction::LSub
        | Instruction::LMul
        | Instruction::LDiv
        | Instruction::LRem
        | Instruction::LShl
        | Instruction::LShr
        | Instruction::LUShr
        | Instruction::LAnd
        | Instruction::LOr
        | Instruction::LXor => {
            pop_ty(stack);
            pop_ty(stack);
            stack.push(IrType::Long);
        }
        Instruction::FAdd
        | Instruction::FSub
        | Instruction::FMul
        | Instruction::FDiv
        | Instruction::FRem => {
            pop_ty(stack);
            pop_ty(stack);
            stack.push(IrType::Float);
        }
        Instruction::DAdd
        | Instruction::DSub
        | Instruction::DMul
        | Instruction::DDiv
        | Instruction::DRem => {
            pop_ty(stack);
            pop_ty(stack);
            stack.push(IrType::Double);
        }
        Instruction::INeg
        | Instruction::L2I
        | Instruction::F2I
        | Instruction::D2I
        | Instruction::I2B
        | Instruction::I2C
        | Instruction::I2S
        | Instruction::ArrayLength
        | Instruction::InstanceOf(_) => {
            pop_ty(stack);
            stack.push(IrType::Int);
        }
        Instruction::LNeg | Instruction::I2L | Instruction::F2L | Instruction::D2L => {
            pop_ty(stack);
            stack.push(IrType::Long);
        }
        Instruction::FNeg | Instruction::I2F | Instruction::L2F | Instruction::D2F => {
            pop_ty(stack);
            stack.push(IrType::Float);
        }
        Instruction::DNeg | Instruction::I2D | Instruction::L2D | Instruction::F2D => {
            pop_ty(stack);
            stack.push(IrType::Double);
        }
        Instruction::IfEq(_)
        | Instruction::IfNe(_)
        | Instruction::IfLt(_)
        | Instruction::IfGe(_)
        | Instruction::IfGt(_)
        | Instruction::IfLe(_)
        | Instruction::IfNull(_)
        | Instruction::IfNonNull(_)
        | Instruction::TableSwitch { .. }
        | Instruction::LookupSwitch { .. }
        | Instruction::MonitorEnter
        | Instruction::MonitorExit => {
            pop_ty(stack);
        }
        Instruction::IfICmpEq(_)
        | Instruction::IfICmpNe(_)
        | Instruction::IfICmpLt(_)
        | Instruction::IfICmpGe(_)
        | Instruction::IfICmpGt(_)
        | Instruction::IfICmpLe(_)
        | Instruction::IfACmpEq(_)
        | Instruction::IfACmpNe(_) => {
            pop_ty(stack);
            pop_ty(stack);
        }
        Instruction::IReturn
        | Instruction::LReturn
        | Instruction::FReturn
        | Instruction::DReturn
        | Instruction::AReturn
        | Instruction::Return
        | Instruction::AThrow => {
            stack.clear();
        }
        Instruction::GetStatic(idx) => {
            let ty = cf
                .constant_pool
                .field_ref(*idx)
                .ok()
                .and_then(|f| parse_field_descriptor(&f.descriptor).ok())
                .map(|ft| IrType::from_field_type(&ft))
                .unwrap_or(IrType::Int);
            stack.push(ty);
        }
        Instruction::PutStatic(_) => {
            pop_ty(stack);
        }
        Instruction::GetField(idx) => {
            pop_ty(stack);
            let ty = cf
                .constant_pool
                .field_ref(*idx)
                .ok()
                .and_then(|f| parse_field_descriptor(&f.descriptor).ok())
                .map(|ft| IrType::from_field_type(&ft))
                .unwrap_or(IrType::Int);
            stack.push(ty);
        }
        Instruction::PutField(_) => {
            pop_ty(stack);
            pop_ty(stack);
        }
        Instruction::InvokeVirtual(idx)
        | Instruction::InvokeSpecial(idx)
        | Instruction::InvokeStatic(idx)
        | Instruction::InvokeInterface { index: idx, .. } => {
            if let Ok(mref) = cf.constant_pool.method_ref(*idx)
                && let Ok(md) = parse_method_descriptor(&mref.descriptor)
            {
                for _ in 0..md.params.len() {
                    pop_ty(stack);
                }
                if !matches!(op, Instruction::InvokeStatic(_)) {
                    let recv_ty = pop_ty(stack);
                    // Initializing an `Uninitialized { class, alloc_pc }` replaces all copies on stack/locals with `Ref(class)`
                    if mref.name == "<init>"
                        && let IrType::Uninitialized { class, alloc_pc } = recv_ty
                    {
                        let init_ty = IrType::Ref(class);
                        for s in stack.iter_mut() {
                            if matches!(s, IrType::Uninitialized { alloc_pc: p, .. } if *p == alloc_pc)
                            {
                                *s = init_ty.clone();
                            }
                        }
                        for l in locals.values_mut() {
                            if matches!(l, IrType::Uninitialized { alloc_pc: p, .. } if *p == alloc_pc)
                            {
                                *l = init_ty.clone();
                            }
                        }
                    }
                }
                let ret_ty = IrType::from_return_type(&md.ret);
                if ret_ty != IrType::Void {
                    stack.push(ret_ty);
                }
            }
        }
        Instruction::InvokeDynamic(_) => {
            // RS2 has 0 invokedynamic instructions across all revisions
            stack.push(IrType::Ref("java/lang/Object".into()));
        }
        Instruction::New(idx) => {
            let cls = cf
                .constant_pool
                .class_name(*idx)
                .unwrap_or("java/lang/Object")
                .to_string();
            stack.push(IrType::Uninitialized {
                class: cls,
                alloc_pc: pc,
            });
        }
        Instruction::NewArray(atype) => {
            pop_ty(stack);
            stack.push(IrType::Array(Box::new(ArrayElemType::from_newarray(
                *atype,
            ))));
        }
        Instruction::ANewArray(idx) => {
            pop_ty(stack);
            let raw = cf
                .constant_pool
                .class_name(*idx)
                .unwrap_or("java/lang/Object");
            let elem = parse_class_entry_as_elem(raw);
            stack.push(IrType::Array(Box::new(elem)));
        }
        Instruction::MultiANewArray { index, dimensions } => {
            for _ in 0..*dimensions {
                pop_ty(stack);
            }
            let raw = cf
                .constant_pool
                .class_name(*index)
                .unwrap_or("[Ljava/lang/Object;");
            let ty = parse_field_descriptor(raw)
                .map(|ft| IrType::from_field_type(&ft))
                .unwrap_or_else(|_| {
                    IrType::Array(Box::new(ArrayElemType::Ref("java/lang/Object".into())))
                });
            stack.push(ty);
        }
        Instruction::CheckCast(idx) => {
            pop_ty(stack);
            let raw = cf
                .constant_pool
                .class_name(*idx)
                .unwrap_or("java/lang/Object");
            let ty = parse_class_entry_as_ir_type(raw);
            stack.push(ty);
        }
        Instruction::Jsr(_) => {
            // Already inlined before simulation
            let _ = hierarchy;
        }
    }
}

fn parse_class_entry_as_elem(raw: &str) -> ArrayElemType {
    if raw.starts_with('[') {
        if let Ok(ft) = parse_field_descriptor(raw) {
            return ArrayElemType::from_field_type(&ft);
        }
    }
    ArrayElemType::Ref(raw.to_string())
}

fn parse_class_entry_as_ir_type(raw: &str) -> IrType {
    if raw.starts_with('[') {
        if let Ok(ft) = parse_field_descriptor(raw) {
            return IrType::from_field_type(&ft);
        }
    }
    IrType::Ref(raw.to_string())
}

fn pop_expr(stack: &mut Vec<IrExpr>) -> IrExpr {
    stack.pop().unwrap_or(IrExpr::IntConst(0))
}

fn materialize_temp(expr: IrExpr, next_temp_id: &mut u32, stmts: &mut Vec<IrStmt>) -> IrExpr {
    if expr.is_pure_atom() {
        return expr;
    }
    let id = *next_temp_id;
    *next_temp_id += 1;
    let ty = normalize_storage_type(&expr.ty());
    stmts.push(IrStmt::AssignTemp {
        id,
        ty: ty.clone(),
        value: expr,
    });
    IrExpr::Temp(id, ty)
}

/// Flush all non-atom expressions currently on the symbolic stack into temporaries
/// before a side-effecting instruction so JVM left-to-right evaluation order is preserved.
fn flush_non_atoms(stack: &mut [IrExpr], next_temp_id: &mut u32, stmts: &mut Vec<IrStmt>) {
    for expr in stack.iter_mut() {
        if !expr.is_pure_atom() {
            let owned = std::mem::replace(expr, IrExpr::Null);
            *expr = materialize_temp(owned, next_temp_id, stmts);
        }
    }
}

fn flush_stack_to_regs(
    stack: &mut Vec<IrExpr>,
    stmts: &mut Vec<IrStmt>,
    stack_regs: &mut BTreeMap<StackReg, IrType>,
    hierarchy: &ClassHierarchy,
) {
    let items: Vec<IrExpr> = std::mem::take(stack);
    for (slot, expr) in items.into_iter().enumerate() {
        let ty = normalize_storage_type(&expr.ty());
        let reg = StackReg {
            slot: slot as u16,
            bucket: ty.bucket(),
        };
        stack_regs
            .entry(reg)
            .and_modify(|cur| *cur = IrType::join(cur, &ty, hierarchy))
            .or_insert_with(|| ty.clone());
        // Avoid redundant `$s0_i = $s0_i`
        if !matches!(&expr, IrExpr::StackReg(r, _) if *r == reg) {
            stmts.push(IrStmt::AssignStackReg {
                reg,
                ty,
                value: expr,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn lift_instruction(
    cf: &ClassFile,
    is_static: bool,
    internal_classes: &BTreeSet<String>,
    hierarchy: &ClassHierarchy,
    _pc: u32,
    op: &Instruction,
    pc_to_block: &HashMap<u32, u32>,
    next_pc: Option<u32>,
    stack: &mut Vec<IrExpr>,
    cur_locals: &mut BTreeMap<LocalVar, IrType>,
    all_locals: &mut BTreeMap<LocalVar, IrType>,
    stack_regs: &mut BTreeMap<StackReg, IrType>,
    next_temp_id: &mut u32,
    stmts: &mut Vec<IrStmt>,
) -> Result<Option<IrTerminator>> {
    let block_of = |pc: u32| -> u32 { pc_to_block.get(&pc).copied().unwrap_or(0) };

    match op {
        Instruction::Nop => {}
        Instruction::AConstNull => stack.push(IrExpr::Null),
        Instruction::IConst(v) => stack.push(IrExpr::IntConst(*v)),
        Instruction::Bipush(v) => stack.push(IrExpr::IntConst(*v as i32)),
        Instruction::Sipush(v) => stack.push(IrExpr::IntConst(*v as i32)),
        Instruction::LConst(v) => stack.push(IrExpr::LongConst(*v)),
        Instruction::FConst(v) => stack.push(IrExpr::FloatConst(*v as f32)),
        Instruction::DConst(v) => stack.push(IrExpr::DoubleConst(*v as f64)),
        Instruction::Ldc(idx) | Instruction::Ldc2W(idx) => {
            let expr = match cf.constant_pool.get(*idx) {
                Some(ConstantPoolEntry::Integer(v)) => IrExpr::IntConst(*v),
                Some(ConstantPoolEntry::Float(v)) => IrExpr::FloatConst(*v),
                Some(ConstantPoolEntry::Long(v)) => IrExpr::LongConst(*v),
                Some(ConstantPoolEntry::Double(v)) => IrExpr::DoubleConst(*v),
                Some(ConstantPoolEntry::String { string_index }) => {
                    let s = cf
                        .constant_pool
                        .utf8(*string_index)
                        .unwrap_or("")
                        .to_string();
                    IrExpr::StringConst(s)
                }
                Some(ConstantPoolEntry::Class { name_index }) => {
                    let c = cf
                        .constant_pool
                        .utf8(*name_index)
                        .unwrap_or("java/lang/Object")
                        .to_string();
                    IrExpr::ClassConst(c)
                }
                _ => IrExpr::Null,
            };
            stack.push(expr);
        }

        Instruction::ILoad(slot) => {
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Int,
            };
            record_local(all_locals, lv, IrType::Int, hierarchy);
            stack.push(IrExpr::Local(lv, IrType::Int));
        }
        Instruction::LLoad(slot) => {
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Long,
            };
            record_local(all_locals, lv, IrType::Long, hierarchy);
            stack.push(IrExpr::Local(lv, IrType::Long));
        }
        Instruction::FLoad(slot) => {
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Float,
            };
            record_local(all_locals, lv, IrType::Float, hierarchy);
            stack.push(IrExpr::Local(lv, IrType::Float));
        }
        Instruction::DLoad(slot) => {
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Double,
            };
            record_local(all_locals, lv, IrType::Double, hierarchy);
            stack.push(IrExpr::Local(lv, IrType::Double));
        }
        Instruction::ALoad(slot) => {
            if !is_static && *slot == 0 {
                stack.push(IrExpr::This(cf.this_class.clone()));
            } else {
                let lv = LocalVar {
                    slot: *slot,
                    bucket: TypeBucket::Ref,
                };
                let ty = cur_locals
                    .get(&lv)
                    .map(normalize_storage_type)
                    .unwrap_or_else(|| IrType::Ref("java/lang/Object".into()));
                record_local(all_locals, lv, ty.clone(), hierarchy);
                stack.push(IrExpr::Local(lv, ty));
            }
        }

        Instruction::IALoad => lift_array_load(ArrayElemType::Int, stack),
        Instruction::LALoad => lift_array_load(ArrayElemType::Long, stack),
        Instruction::FALoad => lift_array_load(ArrayElemType::Float, stack),
        Instruction::DALoad => lift_array_load(ArrayElemType::Double, stack),
        Instruction::CALoad => lift_array_load(ArrayElemType::Char, stack),
        Instruction::SALoad => lift_array_load(ArrayElemType::Short, stack),
        Instruction::BALoad => {
            let index = pop_expr(stack);
            let array = pop_expr(stack);
            let elem = match array.ty() {
                IrType::Array(inner) if *inner == ArrayElemType::Boolean => ArrayElemType::Boolean,
                _ => ArrayElemType::Byte,
            };
            stack.push(IrExpr::ArrayLoad {
                elem,
                array: Box::new(array),
                index: Box::new(index),
            });
        }
        Instruction::AALoad => {
            let index = pop_expr(stack);
            let array = pop_expr(stack);
            let elem = match array.ty() {
                IrType::Array(inner) => *inner,
                _ => ArrayElemType::Ref("java/lang/Object".into()),
            };
            stack.push(IrExpr::ArrayLoad {
                elem,
                array: Box::new(array),
                index: Box::new(index),
            });
        }

        Instruction::IStore(slot) => {
            let val = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Int,
            };
            cur_locals.insert(lv, IrType::Int);
            record_local(all_locals, lv, IrType::Int, hierarchy);
            stmts.push(IrStmt::AssignLocal {
                dst: lv,
                value: val,
            });
        }
        Instruction::LStore(slot) => {
            let val = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Long,
            };
            cur_locals.insert(lv, IrType::Long);
            record_local(all_locals, lv, IrType::Long, hierarchy);
            stmts.push(IrStmt::AssignLocal {
                dst: lv,
                value: val,
            });
        }
        Instruction::FStore(slot) => {
            let val = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Float,
            };
            cur_locals.insert(lv, IrType::Float);
            record_local(all_locals, lv, IrType::Float, hierarchy);
            stmts.push(IrStmt::AssignLocal {
                dst: lv,
                value: val,
            });
        }
        Instruction::DStore(slot) => {
            let val = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Double,
            };
            cur_locals.insert(lv, IrType::Double);
            record_local(all_locals, lv, IrType::Double, hierarchy);
            stmts.push(IrStmt::AssignLocal {
                dst: lv,
                value: val,
            });
        }
        Instruction::AStore(slot) => {
            let val = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            let lv = LocalVar {
                slot: *slot,
                bucket: TypeBucket::Ref,
            };
            let ty = normalize_storage_type(&val.ty());
            cur_locals.insert(lv, ty.clone());
            record_local(all_locals, lv, ty, hierarchy);
            stmts.push(IrStmt::AssignLocal {
                dst: lv,
                value: val,
            });
        }

        Instruction::IAStore => lift_array_store(ArrayElemType::Int, stack, next_temp_id, stmts),
        Instruction::LAStore => lift_array_store(ArrayElemType::Long, stack, next_temp_id, stmts),
        Instruction::FAStore => lift_array_store(ArrayElemType::Float, stack, next_temp_id, stmts),
        Instruction::DAStore => lift_array_store(ArrayElemType::Double, stack, next_temp_id, stmts),
        Instruction::CAStore => lift_array_store(ArrayElemType::Char, stack, next_temp_id, stmts),
        Instruction::SAStore => lift_array_store(ArrayElemType::Short, stack, next_temp_id, stmts),
        Instruction::BAStore => {
            let value = pop_expr(stack);
            let index = pop_expr(stack);
            let array = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            let elem = match array.ty() {
                IrType::Array(inner) if *inner == ArrayElemType::Boolean => ArrayElemType::Boolean,
                _ => ArrayElemType::Byte,
            };
            stmts.push(IrStmt::ArrayStore {
                elem,
                array,
                index,
                value,
            });
        }
        Instruction::AAStore => {
            let value = pop_expr(stack);
            let index = pop_expr(stack);
            let array = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            let elem = match array.ty() {
                IrType::Array(inner) => *inner,
                _ => ArrayElemType::Ref("java/lang/Object".into()),
            };
            stmts.push(IrStmt::ArrayStore {
                elem,
                array,
                index,
                value,
            });
        }

        Instruction::Pop => {
            let v = pop_expr(stack);
            if !v.is_pure_atom() {
                stmts.push(IrStmt::Expr(v));
            }
        }
        Instruction::Pop2 => {
            let v1 = pop_expr(stack);
            let cat2 = v1.ty().is_category2();
            if !v1.is_pure_atom() {
                stmts.push(IrStmt::Expr(v1));
            }
            if !cat2 {
                let v2 = pop_expr(stack);
                if !v2.is_pure_atom() {
                    stmts.push(IrStmt::Expr(v2));
                }
            }
        }
        Instruction::Dup => {
            let v = pop_expr(stack);
            // Keep Alloc unduplicated-in-place via temp? No, Alloc MUST be materialized to a single temp so both copies share the SAME object!
            let t = if matches!(v, IrExpr::Alloc(_)) {
                materialize_temp(v, next_temp_id, stmts)
            } else {
                materialize_temp(v, next_temp_id, stmts)
            };
            stack.push(t.clone());
            stack.push(t);
        }
        Instruction::DupX1 => {
            let v1 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            let v2 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            stack.push(v1.clone());
            stack.push(v2);
            stack.push(v1);
        }
        Instruction::DupX2 => {
            let v1 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            let v2 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            if v2.ty().is_category2() {
                stack.push(v1.clone());
                stack.push(v2);
                stack.push(v1);
            } else {
                let v3 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                stack.push(v1.clone());
                stack.push(v3);
                stack.push(v2);
                stack.push(v1);
            }
        }
        Instruction::Dup2 => {
            let v1 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            if v1.ty().is_category2() {
                stack.push(v1.clone());
                stack.push(v1);
            } else {
                let v2 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                stack.push(v2.clone());
                stack.push(v1.clone());
                stack.push(v2);
                stack.push(v1);
            }
        }
        Instruction::Dup2X1 => {
            let v1 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            if v1.ty().is_category2() {
                let v2 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                stack.push(v1.clone());
                stack.push(v2);
                stack.push(v1);
            } else {
                let v2 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                let v3 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                stack.push(v2.clone());
                stack.push(v1.clone());
                stack.push(v3);
                stack.push(v2);
                stack.push(v1);
            }
        }
        Instruction::Dup2X2 => {
            let v1 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            if v1.ty().is_category2() {
                let v2 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                if v2.ty().is_category2() {
                    stack.push(v1.clone());
                    stack.push(v2);
                    stack.push(v1);
                } else {
                    let v3 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                    stack.push(v1.clone());
                    stack.push(v3);
                    stack.push(v2);
                    stack.push(v1);
                }
            } else {
                let v2 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                let v3 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                if v3.ty().is_category2() {
                    stack.push(v2.clone());
                    stack.push(v1.clone());
                    stack.push(v3);
                    stack.push(v2);
                    stack.push(v1);
                } else {
                    let v4 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
                    stack.push(v2.clone());
                    stack.push(v1.clone());
                    stack.push(v4);
                    stack.push(v3);
                    stack.push(v2);
                    stack.push(v1);
                }
            }
        }
        Instruction::Swap => {
            let v1 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            let v2 = materialize_temp(pop_expr(stack), next_temp_id, stmts);
            stack.push(v1);
            stack.push(v2);
        }

        // Binary arithmetic/bitwise/compare ops
        Instruction::IAdd => lift_binop(BinOp::IAdd, IrType::Int, stack),
        Instruction::ISub => lift_binop(BinOp::ISub, IrType::Int, stack),
        Instruction::IMul => lift_binop(BinOp::IMul, IrType::Int, stack),
        Instruction::IDiv => lift_binop(BinOp::IDiv, IrType::Int, stack),
        Instruction::IRem => lift_binop(BinOp::IRem, IrType::Int, stack),
        Instruction::IShl => lift_binop(BinOp::IShl, IrType::Int, stack),
        Instruction::IShr => lift_binop(BinOp::IShr, IrType::Int, stack),
        Instruction::IUShr => lift_binop(BinOp::IUShr, IrType::Int, stack),
        Instruction::IAnd => lift_binop(BinOp::IAnd, IrType::Int, stack),
        Instruction::IOr => lift_binop(BinOp::IOr, IrType::Int, stack),
        Instruction::IXor => lift_binop(BinOp::IXor, IrType::Int, stack),

        Instruction::LAdd => lift_binop(BinOp::LAdd, IrType::Long, stack),
        Instruction::LSub => lift_binop(BinOp::LSub, IrType::Long, stack),
        Instruction::LMul => lift_binop(BinOp::LMul, IrType::Long, stack),
        Instruction::LDiv => lift_binop(BinOp::LDiv, IrType::Long, stack),
        Instruction::LRem => lift_binop(BinOp::LRem, IrType::Long, stack),
        Instruction::LShl => lift_binop(BinOp::LShl, IrType::Long, stack),
        Instruction::LShr => lift_binop(BinOp::LShr, IrType::Long, stack),
        Instruction::LUShr => lift_binop(BinOp::LUShr, IrType::Long, stack),
        Instruction::LAnd => lift_binop(BinOp::LAnd, IrType::Long, stack),
        Instruction::LOr => lift_binop(BinOp::LOr, IrType::Long, stack),
        Instruction::LXor => lift_binop(BinOp::LXor, IrType::Long, stack),

        Instruction::FAdd => lift_binop(BinOp::FAdd, IrType::Float, stack),
        Instruction::FSub => lift_binop(BinOp::FSub, IrType::Float, stack),
        Instruction::FMul => lift_binop(BinOp::FMul, IrType::Float, stack),
        Instruction::FDiv => lift_binop(BinOp::FDiv, IrType::Float, stack),
        Instruction::FRem => lift_binop(BinOp::FRem, IrType::Float, stack),

        Instruction::DAdd => lift_binop(BinOp::DAdd, IrType::Double, stack),
        Instruction::DSub => lift_binop(BinOp::DSub, IrType::Double, stack),
        Instruction::DMul => lift_binop(BinOp::DMul, IrType::Double, stack),
        Instruction::DDiv => lift_binop(BinOp::DDiv, IrType::Double, stack),
        Instruction::DRem => lift_binop(BinOp::DRem, IrType::Double, stack),

        Instruction::LCmp => lift_binop(BinOp::LCmp, IrType::Int, stack),
        Instruction::FCmpL => lift_binop(BinOp::FCmpL, IrType::Int, stack),
        Instruction::FCmpG => lift_binop(BinOp::FCmpG, IrType::Int, stack),
        Instruction::DCmpL => lift_binop(BinOp::DCmpL, IrType::Int, stack),
        Instruction::DCmpG => lift_binop(BinOp::DCmpG, IrType::Int, stack),

        Instruction::IInc { index, delta } => {
            flush_non_atoms(stack, next_temp_id, stmts);
            let lv = LocalVar {
                slot: *index,
                bucket: TypeBucket::Int,
            };
            record_local(all_locals, lv, IrType::Int, hierarchy);
            stmts.push(IrStmt::AssignLocal {
                dst: lv,
                value: IrExpr::BinOp {
                    op: BinOp::IAdd,
                    lhs: Box::new(IrExpr::Local(lv, IrType::Int)),
                    rhs: Box::new(IrExpr::IntConst(*delta as i32)),
                    ty: IrType::Int,
                },
            });
        }

        // Unary & conversion ops
        Instruction::INeg => lift_unop(UnOp::INeg, IrType::Int, stack),
        Instruction::LNeg => lift_unop(UnOp::LNeg, IrType::Long, stack),
        Instruction::FNeg => lift_unop(UnOp::FNeg, IrType::Float, stack),
        Instruction::DNeg => lift_unop(UnOp::DNeg, IrType::Double, stack),
        Instruction::I2L => lift_unop(UnOp::I2L, IrType::Long, stack),
        Instruction::I2F => lift_unop(UnOp::I2F, IrType::Float, stack),
        Instruction::I2D => lift_unop(UnOp::I2D, IrType::Double, stack),
        Instruction::L2I => lift_unop(UnOp::L2I, IrType::Int, stack),
        Instruction::L2F => lift_unop(UnOp::L2F, IrType::Float, stack),
        Instruction::L2D => lift_unop(UnOp::L2D, IrType::Double, stack),
        Instruction::F2I => lift_unop(UnOp::F2I, IrType::Int, stack),
        Instruction::F2L => lift_unop(UnOp::F2L, IrType::Long, stack),
        Instruction::F2D => lift_unop(UnOp::F2D, IrType::Double, stack),
        Instruction::D2I => lift_unop(UnOp::D2I, IrType::Int, stack),
        Instruction::D2L => lift_unop(UnOp::D2L, IrType::Long, stack),
        Instruction::D2F => lift_unop(UnOp::D2F, IrType::Float, stack),
        Instruction::I2B => lift_unop(UnOp::I2B, IrType::Int, stack),
        Instruction::I2C => lift_unop(UnOp::I2C, IrType::Int, stack),
        Instruction::I2S => lift_unop(UnOp::I2S, IrType::Int, stack),

        // Conditional branches
        Instruction::IfEq(t)
        | Instruction::IfNe(t)
        | Instruction::IfLt(t)
        | Instruction::IfGe(t)
        | Instruction::IfGt(t)
        | Instruction::IfLe(t) => {
            let cmp = match op {
                Instruction::IfEq(_) => CmpOp::Eq,
                Instruction::IfNe(_) => CmpOp::Ne,
                Instruction::IfLt(_) => CmpOp::Lt,
                Instruction::IfGe(_) => CmpOp::Ge,
                Instruction::IfGt(_) => CmpOp::Gt,
                Instruction::IfLe(_) => CmpOp::Le,
                _ => unreachable!(),
            };
            let lhs = pop_expr(stack);
            flush_stack_to_regs(stack, stmts, stack_regs, hierarchy);
            return Ok(Some(IrTerminator::CondBranch {
                cond: IrCondition::IntCmp {
                    op: cmp,
                    lhs,
                    rhs: IrExpr::IntConst(0),
                },
                true_target: block_of(*t),
                false_target: block_of(next_pc.unwrap_or(0)),
            }));
        }

        Instruction::IfICmpEq(t)
        | Instruction::IfICmpNe(t)
        | Instruction::IfICmpLt(t)
        | Instruction::IfICmpGe(t)
        | Instruction::IfICmpGt(t)
        | Instruction::IfICmpLe(t) => {
            let cmp = match op {
                Instruction::IfICmpEq(_) => CmpOp::Eq,
                Instruction::IfICmpNe(_) => CmpOp::Ne,
                Instruction::IfICmpLt(_) => CmpOp::Lt,
                Instruction::IfICmpGe(_) => CmpOp::Ge,
                Instruction::IfICmpGt(_) => CmpOp::Gt,
                Instruction::IfICmpLe(_) => CmpOp::Le,
                _ => unreachable!(),
            };
            let rhs = pop_expr(stack);
            let lhs = pop_expr(stack);
            flush_stack_to_regs(stack, stmts, stack_regs, hierarchy);
            return Ok(Some(IrTerminator::CondBranch {
                cond: IrCondition::IntCmp { op: cmp, lhs, rhs },
                true_target: block_of(*t),
                false_target: block_of(next_pc.unwrap_or(0)),
            }));
        }

        Instruction::IfACmpEq(t) | Instruction::IfACmpNe(t) => {
            let eq = matches!(op, Instruction::IfACmpEq(_));
            let rhs = pop_expr(stack);
            let lhs = pop_expr(stack);
            flush_stack_to_regs(stack, stmts, stack_regs, hierarchy);
            return Ok(Some(IrTerminator::CondBranch {
                cond: IrCondition::RefCmp { eq, lhs, rhs },
                true_target: block_of(*t),
                false_target: block_of(next_pc.unwrap_or(0)),
            }));
        }

        Instruction::IfNull(t) | Instruction::IfNonNull(t) => {
            let is_null = matches!(op, Instruction::IfNull(_));
            let expr = pop_expr(stack);
            flush_stack_to_regs(stack, stmts, stack_regs, hierarchy);
            return Ok(Some(IrTerminator::CondBranch {
                cond: IrCondition::IsNull { is_null, expr },
                true_target: block_of(*t),
                false_target: block_of(next_pc.unwrap_or(0)),
            }));
        }

        Instruction::Goto(t) => {
            flush_stack_to_regs(stack, stmts, stack_regs, hierarchy);
            return Ok(Some(IrTerminator::Goto(block_of(*t))));
        }

        Instruction::TableSwitch {
            default,
            low,
            targets,
            ..
        } => {
            let expr = pop_expr(stack);
            flush_stack_to_regs(stack, stmts, stack_regs, hierarchy);
            let cases: Vec<(i32, u32)> = targets
                .iter()
                .enumerate()
                .map(|(i, &t)| (low.wrapping_add(i as i32), block_of(t)))
                .collect();
            return Ok(Some(IrTerminator::Switch {
                expr,
                cases,
                default_target: block_of(*default),
            }));
        }

        Instruction::LookupSwitch { default, pairs } => {
            let expr = pop_expr(stack);
            flush_stack_to_regs(stack, stmts, stack_regs, hierarchy);
            let cases: Vec<(i32, u32)> = pairs.iter().map(|&(k, t)| (k, block_of(t))).collect();
            return Ok(Some(IrTerminator::Switch {
                expr,
                cases,
                default_target: block_of(*default),
            }));
        }

        Instruction::IReturn
        | Instruction::LReturn
        | Instruction::FReturn
        | Instruction::DReturn
        | Instruction::AReturn => {
            let val = pop_expr(stack);
            stack.clear();
            return Ok(Some(IrTerminator::Return(Some(val))));
        }
        Instruction::Return => {
            stack.clear();
            return Ok(Some(IrTerminator::Return(None)));
        }
        Instruction::AThrow => {
            let ex = pop_expr(stack);
            stack.clear();
            return Ok(Some(IrTerminator::Throw(ex)));
        }

        Instruction::GetStatic(idx) => {
            let field = hierarchy.resolve_static_field(cf.constant_pool.field_ref(*idx)?);
            let ft = parse_field_descriptor(&field.descriptor)?;
            let ty = IrType::from_field_type(&ft);
            stack.push(IrExpr::GetStatic { field, ty });
        }
        Instruction::PutStatic(idx) => {
            let field = hierarchy.resolve_static_field(cf.constant_pool.field_ref(*idx)?);
            let value = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            stmts.push(IrStmt::PutStatic { field, value });
        }
        Instruction::GetField(idx) => {
            let field = cf.constant_pool.field_ref(*idx)?;
            let ft = parse_field_descriptor(&field.descriptor)?;
            let ty = IrType::from_field_type(&ft);
            let receiver = pop_expr(stack);
            stack.push(IrExpr::GetField {
                field,
                receiver: Box::new(receiver),
                ty,
            });
        }
        Instruction::PutField(idx) => {
            let field = cf.constant_pool.field_ref(*idx)?;
            let value = pop_expr(stack);
            let receiver = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            stmts.push(IrStmt::PutField {
                field,
                receiver,
                value,
            });
        }

        Instruction::InvokeVirtual(idx)
        | Instruction::InvokeSpecial(idx)
        | Instruction::InvokeStatic(idx)
        | Instruction::InvokeInterface { index: idx, .. } => {
            let mref = cf.constant_pool.method_ref(*idx)?;
            let md = parse_method_descriptor(&mref.descriptor)?;
            let kind = match op {
                Instruction::InvokeVirtual(_) => InvokeKind::Virtual,
                Instruction::InvokeSpecial(_) => InvokeKind::Special,
                Instruction::InvokeStatic(_) => InvokeKind::Static,
                Instruction::InvokeInterface { .. } => InvokeKind::Interface,
                _ => unreachable!(),
            };

            let mut args = Vec::with_capacity(md.params.len());
            for _ in 0..md.params.len() {
                args.push(pop_expr(stack));
            }
            args.reverse();

            let receiver = if kind == InvokeKind::Static {
                None
            } else {
                Some(pop_expr(stack))
            };

            // Special handling for external/JDK `new Foo(...)`:
            // When `New(external)` was followed by `Dup` (which bound a temp `t = Alloc(cls)`)
            // and now `InvokeSpecial(external, "<init>", desc)` runs on `t`,
            // rewrite `t = Alloc(cls)` in `stmts` to `t = NewExternal { class, ctor_desc, args }`!
            if kind == InvokeKind::Special
                && mref.name == "<init>"
                && !internal_classes.contains(&mref.owner)
                && let Some(recv) = &receiver
            {
                if let IrExpr::Temp(tid, _) = recv
                    && rewrite_alloc_temp_to_external(stmts, *tid, &mref, &args)
                {
                    return Ok(None);
                }
                if let IrExpr::Alloc(cls) = recv
                    && cls == &mref.owner
                {
                    flush_non_atoms(stack, next_temp_id, stmts);
                    stmts.push(IrStmt::Expr(IrExpr::NewExternal {
                        class: mref.owner.clone(),
                        ctor_desc: mref.descriptor.clone(),
                        args,
                    }));
                    return Ok(None);
                }
            }

            flush_non_atoms(stack, next_temp_id, stmts);
            let ret_ty = IrType::from_return_type(&md.ret);
            let call = IrExpr::Invoke {
                kind,
                method: mref,
                receiver: receiver.map(Box::new),
                args,
                ret_ty: ret_ty.clone(),
            };

            if ret_ty == IrType::Void {
                stmts.push(IrStmt::Expr(call));
            } else {
                // Materialize call result immediately to preserve side-effect ordering
                let t = materialize_temp(call, next_temp_id, stmts);
                stack.push(t);
            }
        }

        Instruction::InvokeDynamic(_) => {
            stack.push(IrExpr::Null);
        }

        Instruction::New(idx) => {
            let cls = cf.constant_pool.class_name(*idx)?.to_string();
            stack.push(IrExpr::Alloc(cls));
        }
        Instruction::NewArray(atype) => {
            let length = pop_expr(stack);
            stack.push(IrExpr::NewArray {
                elem: ArrayElemType::from_newarray(*atype),
                length: Box::new(length),
            });
        }
        Instruction::ANewArray(idx) => {
            let raw = cf.constant_pool.class_name(*idx)?;
            let elem = parse_class_entry_as_elem(raw);
            let length = pop_expr(stack);
            stack.push(IrExpr::NewArray {
                elem,
                length: Box::new(length),
            });
        }
        Instruction::MultiANewArray { index, dimensions } => {
            let raw = cf.constant_pool.class_name(*index)?;
            let elem = match parse_field_descriptor(raw) {
                Ok(lazarus_classfile::FieldType::Array(inner)) => {
                    ArrayElemType::from_field_type(&inner)
                }
                _ => ArrayElemType::Ref(
                    class_name_from_type_entry(raw)
                        .unwrap_or("java/lang/Object")
                        .to_string(),
                ),
            };
            let mut dims = Vec::with_capacity(*dimensions as usize);
            for _ in 0..*dimensions {
                dims.push(pop_expr(stack));
            }
            dims.reverse();
            stack.push(IrExpr::MultiANewArray { elem, dims });
        }
        Instruction::ArrayLength => {
            let arr = pop_expr(stack);
            stack.push(IrExpr::ArrayLength(Box::new(arr)));
        }
        Instruction::CheckCast(idx) => {
            let raw = cf.constant_pool.class_name(*idx)?;
            let target = parse_class_entry_as_ir_type(raw);
            let expr = pop_expr(stack);
            stack.push(IrExpr::CheckCast {
                expr: Box::new(expr),
                target,
            });
        }
        Instruction::InstanceOf(idx) => {
            let raw = cf.constant_pool.class_name(*idx)?;
            let target = parse_class_entry_as_ir_type(raw);
            let expr = pop_expr(stack);
            stack.push(IrExpr::InstanceOf {
                expr: Box::new(expr),
                target,
            });
        }
        Instruction::MonitorEnter => {
            let obj = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            stmts.push(IrStmt::MonitorEnter(obj));
        }
        Instruction::MonitorExit => {
            let obj = pop_expr(stack);
            flush_non_atoms(stack, next_temp_id, stmts);
            stmts.push(IrStmt::MonitorExit(obj));
        }
        Instruction::Jsr(_) | Instruction::Ret(_) => {}
    }

    Ok(None)
}

fn rewrite_alloc_temp_to_external(
    stmts: &mut Vec<IrStmt>,
    tid: u32,
    mref: &MemberRef,
    args: &[IrExpr],
) -> bool {
    // Only rewrite if `AssignTemp { id: tid, value: Alloc(cls) }` exists in this block.
    // We remove the earlier dummy `Alloc` assignment and append the `NewExternal` assignment
    // at the current point (after all argument evaluations!) so evaluation order stays exact!
    if let Some(pos) = stmts.iter().rposition(|s| {
        matches!(
            s,
            IrStmt::AssignTemp {
                id,
                value: IrExpr::Alloc(cls),
                ..
            } if *id == tid && cls == &mref.owner
        )
    }) {
        // Check if `tid` was read between `pos` and now (rare, e.g. stored into another var before <init>)
        let used_between = stmts[pos + 1..].iter().any(|s| stmt_mentions_temp(s, tid));
        if !used_between {
            stmts.remove(pos);
            stmts.push(IrStmt::AssignTemp {
                id: tid,
                ty: IrType::Ref(mref.owner.clone()),
                value: IrExpr::NewExternal {
                    class: mref.owner.clone(),
                    ctor_desc: mref.descriptor.clone(),
                    args: args.to_vec(),
                },
            });
            return true;
        }
    }
    false
}

fn stmt_mentions_temp(stmt: &IrStmt, tid: u32) -> bool {
    match stmt {
        IrStmt::AssignLocal { value, .. }
        | IrStmt::AssignTemp { value, .. }
        | IrStmt::AssignStackReg { value, .. }
        | IrStmt::PutStatic { value, .. }
        | IrStmt::Expr(value)
        | IrStmt::MonitorEnter(value)
        | IrStmt::MonitorExit(value) => expr_mentions_temp(value, tid),
        IrStmt::ArrayStore {
            array,
            index,
            value,
            ..
        } => {
            expr_mentions_temp(array, tid)
                || expr_mentions_temp(index, tid)
                || expr_mentions_temp(value, tid)
        }
        IrStmt::PutField {
            receiver, value, ..
        } => expr_mentions_temp(receiver, tid) || expr_mentions_temp(value, tid),
    }
}

fn expr_mentions_temp(expr: &IrExpr, tid: u32) -> bool {
    match expr {
        IrExpr::Temp(id, _) => *id == tid,
        IrExpr::BinOp { lhs, rhs, .. } => {
            expr_mentions_temp(lhs, tid) || expr_mentions_temp(rhs, tid)
        }
        IrExpr::UnOp { operand, .. }
        | IrExpr::ArrayLength(operand)
        | IrExpr::GetField {
            receiver: operand, ..
        }
        | IrExpr::NewArray {
            length: operand, ..
        }
        | IrExpr::CheckCast { expr: operand, .. }
        | IrExpr::InstanceOf { expr: operand, .. } => expr_mentions_temp(operand, tid),
        IrExpr::ArrayLoad { array, index, .. } => {
            expr_mentions_temp(array, tid) || expr_mentions_temp(index, tid)
        }
        IrExpr::Invoke { receiver, args, .. } => {
            receiver
                .as_ref()
                .is_some_and(|r| expr_mentions_temp(r, tid))
                || args.iter().any(|a| expr_mentions_temp(a, tid))
        }
        IrExpr::NewExternal { args, .. }
        | IrExpr::NewObject { args, .. }
        | IrExpr::MultiANewArray { dims: args, .. } => {
            args.iter().any(|a| expr_mentions_temp(a, tid))
        }
        _ => false,
    }
}

fn record_local(
    all_locals: &mut BTreeMap<LocalVar, IrType>,
    lv: LocalVar,
    ty: IrType,
    hierarchy: &ClassHierarchy,
) {
    let norm = normalize_storage_type(&ty);
    all_locals
        .entry(lv)
        .and_modify(|cur| *cur = IrType::join(cur, &norm, hierarchy))
        .or_insert(norm);
}

fn lift_array_load(elem: ArrayElemType, stack: &mut Vec<IrExpr>) {
    let index = pop_expr(stack);
    let array = pop_expr(stack);
    stack.push(IrExpr::ArrayLoad {
        elem,
        array: Box::new(array),
        index: Box::new(index),
    });
}

fn lift_array_store(
    elem: ArrayElemType,
    stack: &mut Vec<IrExpr>,
    next_temp_id: &mut u32,
    stmts: &mut Vec<IrStmt>,
) {
    let value = pop_expr(stack);
    let index = pop_expr(stack);
    let array = pop_expr(stack);
    flush_non_atoms(stack, next_temp_id, stmts);
    stmts.push(IrStmt::ArrayStore {
        elem,
        array,
        index,
        value,
    });
}

fn lift_binop(op: BinOp, ty: IrType, stack: &mut Vec<IrExpr>) {
    let rhs = pop_expr(stack);
    let lhs = pop_expr(stack);
    stack.push(IrExpr::BinOp {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
        ty,
    });
}

fn lift_unop(op: UnOp, ty: IrType, stack: &mut Vec<IrExpr>) {
    let operand = pop_expr(stack);
    stack.push(IrExpr::UnOp {
        op,
        operand: Box::new(operand),
        ty,
    });
}
