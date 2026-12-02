//! Fixes the socket reader stall in clients from builds 600 to 647 (ported from rs-majula's
//! `deploy/client/patch_client_reader.py`).
//!
//! From build 600 a `Runnable` thread reads the game socket into a ring buffer. Its free-space check
//! counts an empty buffer (read position == write position, not at 0) as full, so the thread can
//! wait forever and the client reconnects 15 s later. Build 648 fixed the check. The fix flips the
//! same comparison (`if_icmplt` <-> `if_icmple`, `if_icmpge` <-> `if_icmpgt`), which changes only
//! the outcome at equality, so an empty buffer has room.
//!
//! The reader is found by its shape, not by name: a `Runnable` whose `run()V` calls
//! `InputStream.read([BII)I`, whose first single-field test is `readPos == 0`, and whose next
//! comparison of `readPos` with one other `int` field picks the arm. A client without a reader
//! thread (before 600) or with the check already right (648 on) is left as it is.

use crate::bytecode::{DecodedInstruction, Instruction};
use crate::classfile::ClassFile;

/// The fix made to a client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SocketReaderFix {
    /// The reader thread's class.
    pub class: String,
    /// The comparison's offset in `run()V`.
    pub pc: u32,
    /// The comparison before and after, e.g. `if_icmplt` and `if_icmple`.
    pub from: &'static str,
    pub to: &'static str,
}

/// Fixes the reader's free-space check in place. `Ok(None)`: no reader thread, or its check is
/// already right. `Err`: a reader whose check does not look like the known one (left unchanged).
pub fn fix_socket_reader_stall(
    classes: &mut [ClassFile],
) -> Result<Option<SocketReaderFix>, String> {
    let mut found: Vec<(usize, usize, usize, String)> = Vec::new();
    for (ci, cls) in classes.iter().enumerate() {
        if !cls.interfaces.iter().any(|i| i == "java/lang/Runnable") {
            continue;
        }
        for (mi, method) in cls.methods.iter().enumerate() {
            let Some(code) = method
                .code
                .as_ref()
                .filter(|_| method.name == "run" && method.descriptor == "()V")
            else {
                continue;
            };
            let reads_socket = code.instructions.iter().any(|x| match x.op {
                Instruction::InvokeVirtual(index) => {
                    cls.constant_pool.method_ref(index).is_ok_and(|m| {
                        m.owner == "java/io/InputStream"
                            && m.name == "read"
                            && m.descriptor == "([BII)I"
                    })
                }
                _ => false,
            });
            if !reads_socket {
                continue;
            }
            if let Some((at, read)) = free_space_check(cls, &code.instructions) {
                found.push((ci, mi, at, read));
            }
        }
    }
    let (ci, mi, at, read) = match found.len() {
        0 => return Ok(None),
        1 => found.pop().unwrap(),
        n => return Err(format!("expected one socket reader thread, found {n}")),
    };
    let class = classes[ci].this_class.clone();
    let ins = &classes[ci].methods[mi].code.as_ref().unwrap().instructions;
    if !reads_at_equal(&classes[ci], ins, at, &read)? {
        return Ok(None);
    }
    let (pc, op) = (ins[at].pc, ins[at].op.clone());
    let (flipped, from, to, byte) = match op {
        Instruction::IfICmpLt(t) => (Instruction::IfICmpLe(t), "if_icmplt", "if_icmple", 0xA4),
        Instruction::IfICmpLe(t) => (Instruction::IfICmpLt(t), "if_icmple", "if_icmplt", 0xA1),
        Instruction::IfICmpGe(t) => (Instruction::IfICmpGt(t), "if_icmpge", "if_icmpgt", 0xA3),
        Instruction::IfICmpGt(t) => (Instruction::IfICmpGe(t), "if_icmpgt", "if_icmpge", 0xA2),
        _ => {
            return Err(format!(
                "{class}.run: the reader's check is not an ordering comparison"
            ));
        }
    };
    let code = classes[ci].methods[mi].code.as_mut().unwrap();
    code.instructions[at].op = flipped;
    code.raw_code[pc as usize] = byte;
    let code = classes[ci].methods[mi].code.as_ref().unwrap();
    if reads_at_equal(&classes[ci], &code.instructions, at, &read)? {
        return Err(format!(
            "{class}.run: flipping {from} did not fix the check"
        ));
    }
    Ok(Some(SocketReaderFix {
        class,
        pc,
        from,
        to,
    }))
}

/// The `int` field an instruction reads with `getfield`.
fn int_field(cls: &ClassFile, x: &DecodedInstruction) -> Option<String> {
    let Instruction::GetField(index) = x.op else {
        return None;
    };
    let f = cls.constant_pool.field_ref(index).ok()?;
    (f.descriptor == "I").then_some(f.name)
}

fn is_branch(op: &Instruction) -> bool {
    use Instruction::*;
    matches!(
        op,
        IfEq(_)
            | IfNe(_)
            | IfLt(_)
            | IfGe(_)
            | IfGt(_)
            | IfLe(_)
            | IfICmpEq(_)
            | IfICmpNe(_)
            | IfICmpLt(_)
            | IfICmpGe(_)
            | IfICmpGt(_)
            | IfICmpLe(_)
            | IfACmpEq(_)
            | IfACmpNe(_)
            | IfNull(_)
            | IfNonNull(_)
    )
}

fn is_int_compare(op: &Instruction) -> bool {
    use Instruction::*;
    matches!(
        op,
        IfICmpEq(_) | IfICmpNe(_) | IfICmpLt(_) | IfICmpGe(_) | IfICmpGt(_) | IfICmpLe(_)
    )
}

fn int_fields(cls: &ClassFile, seg: &[DecodedInstruction]) -> Vec<String> {
    let mut fields: Vec<String> = seg.iter().filter_map(|x| int_field(cls, x)).collect();
    fields.sort();
    fields.dedup();
    fields
}

/// The read/write comparison in `run()`'s free-space check: (its index, the read field).
fn free_space_check(cls: &ClassFile, ins: &[DecodedInstruction]) -> Option<(usize, String)> {
    // The `readPos == 0` test: a branch on one int field, against zero (`ifeq`/`ifne`, or the
    // obfuscator's `if_icmpeq`/`if_icmpne` of two negated values).
    let mut prev = 0;
    let mut zero = None;
    for (i, x) in ins.iter().enumerate() {
        if !is_branch(&x.op) {
            continue;
        }
        let seg = &ins[prev..i];
        let fields = int_fields(cls, seg);
        let negated = seg
            .iter()
            .filter(|x| x.op == Instruction::IConst(-1))
            .count()
            >= 2;
        let zero_test = matches!(x.op, Instruction::IfEq(_) | Instruction::IfNe(_))
            || (matches!(x.op, Instruction::IfICmpEq(_) | Instruction::IfICmpNe(_)) && negated);
        if fields.len() == 1 && zero_test {
            zero = Some((i, fields.into_iter().next().unwrap()));
            break;
        }
        prev = i + 1;
    }
    let (zero, read) = zero?;
    // The next comparison of `readPos` with one other int field (`writePos`).
    let mut prev = zero + 1;
    for i in zero + 1..ins.len() {
        let op = &ins[i].op;
        if is_int_compare(op) {
            let fields = int_fields(cls, &ins[prev..i]);
            if fields.len() == 2 && fields.contains(&read) {
                return Some((i, read));
            }
        }
        if is_branch(op) || matches!(op, Instruction::Goto(_) | Instruction::IStore(_)) {
            prev = i + 1;
        }
    }
    None
}

/// Whether the arm `run()` takes when read == write is the one that reads `read` (the bug: that
/// arm computes the space as `readPos - writePos - 1`).
fn reads_at_equal(
    cls: &ClassFile,
    ins: &[DecodedInstruction],
    at: usize,
    read: &str,
) -> Result<bool, String> {
    // an arm, up to the store of the space it computes
    let arm = |start: usize| {
        for x in &ins[start..] {
            if int_field(cls, x).as_deref() == Some(read) {
                return true;
            }
            if matches!(x.op, Instruction::IStore(_)) {
                return false;
            }
        }
        false
    };
    let (op, target) = match ins[at].op {
        Instruction::IfICmpEq(t) => ("eq", t),
        Instruction::IfICmpNe(t) => ("ne", t),
        Instruction::IfICmpLt(t) => ("lt", t),
        Instruction::IfICmpGe(t) => ("ge", t),
        Instruction::IfICmpGt(t) => ("gt", t),
        Instruction::IfICmpLe(t) => ("le", t),
        _ => return Err("the reader's check is not an int comparison".to_string()),
    };
    let jump_at = ins
        .iter()
        .position(|x| x.pc == target)
        .ok_or("the reader's check jumps outside its method")?;
    let (fall, jump) = (arm(at + 1), arm(jump_at));
    if fall == jump {
        return Err("the free-space check's arms don't look like the socket reader's".to_string());
    }
    // taken at equality: ==, >=, <=
    Ok(if matches!(op, "eq" | "ge" | "le") {
        jump
    } else {
        fall
    })
}
