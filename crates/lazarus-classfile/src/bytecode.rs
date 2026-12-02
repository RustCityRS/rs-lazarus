use serde::{Deserialize, Serialize};

use crate::error::{ClassFileError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NewArrayType {
    Boolean = 4,
    Char = 5,
    Float = 6,
    Double = 7,
    Byte = 8,
    Short = 9,
    Int = 10,
    Long = 11,
}

impl NewArrayType {
    pub fn from_atype(code: u8) -> Option<Self> {
        match code {
            4 => Some(Self::Boolean),
            5 => Some(Self::Char),
            6 => Some(Self::Float),
            7 => Some(Self::Double),
            8 => Some(Self::Byte),
            9 => Some(Self::Short),
            10 => Some(Self::Int),
            11 => Some(Self::Long),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecodedInstruction {
    pub pc: u32,
    pub len: u32,
    pub op: Instruction,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Instruction {
    Nop,
    AConstNull,
    IConst(i32),
    LConst(i64),
    FConst(u8),
    DConst(u8),
    Bipush(i8),
    Sipush(i16),
    Ldc(u16),
    Ldc2W(u16),

    ILoad(u16),
    LLoad(u16),
    FLoad(u16),
    DLoad(u16),
    ALoad(u16),

    IALoad,
    LALoad,
    FALoad,
    DALoad,
    AALoad,
    BALoad,
    CALoad,
    SALoad,

    IStore(u16),
    LStore(u16),
    FStore(u16),
    DStore(u16),
    AStore(u16),

    IAStore,
    LAStore,
    FAStore,
    DAStore,
    AAStore,
    BAStore,
    CAStore,
    SAStore,

    Pop,
    Pop2,
    Dup,
    DupX1,
    DupX2,
    Dup2,
    Dup2X1,
    Dup2X2,
    Swap,

    IAdd,
    LAdd,
    FAdd,
    DAdd,
    ISub,
    LSub,
    FSub,
    DSub,
    IMul,
    LMul,
    FMul,
    DMul,
    IDiv,
    LDiv,
    FDiv,
    DDiv,
    IRem,
    LRem,
    FRem,
    DRem,
    INeg,
    LNeg,
    FNeg,
    DNeg,

    IShl,
    LShl,
    IShr,
    LShr,
    IUShr,
    LUShr,
    IAnd,
    LAnd,
    IOr,
    LOr,
    IXor,
    LXor,
    IInc {
        index: u16,
        delta: i16,
    },

    I2L,
    I2F,
    I2D,
    L2I,
    L2F,
    L2D,
    F2I,
    F2L,
    F2D,
    D2I,
    D2L,
    D2F,
    I2B,
    I2C,
    I2S,

    LCmp,
    FCmpL,
    FCmpG,
    DCmpL,
    DCmpG,

    IfEq(u32),
    IfNe(u32),
    IfLt(u32),
    IfGe(u32),
    IfGt(u32),
    IfLe(u32),
    IfICmpEq(u32),
    IfICmpNe(u32),
    IfICmpLt(u32),
    IfICmpGe(u32),
    IfICmpGt(u32),
    IfICmpLe(u32),
    IfACmpEq(u32),
    IfACmpNe(u32),
    IfNull(u32),
    IfNonNull(u32),

    Goto(u32),
    Jsr(u32),
    Ret(u16),

    TableSwitch {
        default: u32,
        low: i32,
        high: i32,
        targets: Vec<u32>,
    },
    LookupSwitch {
        default: u32,
        pairs: Vec<(i32, u32)>,
    },

    IReturn,
    LReturn,
    FReturn,
    DReturn,
    AReturn,
    Return,

    GetStatic(u16),
    PutStatic(u16),
    GetField(u16),
    PutField(u16),

    InvokeVirtual(u16),
    InvokeSpecial(u16),
    InvokeStatic(u16),
    InvokeInterface {
        index: u16,
        count: u8,
    },
    InvokeDynamic(u16),

    New(u16),
    NewArray(NewArrayType),
    ANewArray(u16),
    ArrayLength,
    AThrow,
    CheckCast(u16),
    InstanceOf(u16),
    MonitorEnter,
    MonitorExit,
    MultiANewArray {
        index: u16,
        dimensions: u8,
    },
}

impl Instruction {
    pub fn is_jsr_or_ret(&self) -> bool {
        matches!(self, Instruction::Jsr(_) | Instruction::Ret(_))
    }

    pub fn falls_through(&self) -> bool {
        !matches!(
            self,
            Instruction::Goto(_)
                | Instruction::Ret(_)
                | Instruction::TableSwitch { .. }
                | Instruction::LookupSwitch { .. }
                | Instruction::IReturn
                | Instruction::LReturn
                | Instruction::FReturn
                | Instruction::DReturn
                | Instruction::AReturn
                | Instruction::Return
                | Instruction::AThrow
        )
    }

    /// Returns all explicit branch target PCs (not including sequential fallthrough).
    pub fn branch_targets(&self) -> Vec<u32> {
        match self {
            Instruction::IfEq(t)
            | Instruction::IfNe(t)
            | Instruction::IfLt(t)
            | Instruction::IfGe(t)
            | Instruction::IfGt(t)
            | Instruction::IfLe(t)
            | Instruction::IfICmpEq(t)
            | Instruction::IfICmpNe(t)
            | Instruction::IfICmpLt(t)
            | Instruction::IfICmpGe(t)
            | Instruction::IfICmpGt(t)
            | Instruction::IfICmpLe(t)
            | Instruction::IfACmpEq(t)
            | Instruction::IfACmpNe(t)
            | Instruction::IfNull(t)
            | Instruction::IfNonNull(t)
            | Instruction::Goto(t)
            | Instruction::Jsr(t) => vec![*t],
            Instruction::TableSwitch {
                default, targets, ..
            } => {
                let mut out = Vec::with_capacity(targets.len() + 1);
                out.push(*default);
                out.extend_from_slice(targets);
                out
            }
            Instruction::LookupSwitch { default, pairs } => {
                let mut out = Vec::with_capacity(pairs.len() + 1);
                out.push(*default);
                out.extend(pairs.iter().map(|(_, t)| *t));
                out
            }
            _ => Vec::new(),
        }
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn read_u8(&mut self) -> Result<u8> {
        let b = *self
            .bytes
            .get(self.pos)
            .ok_or(ClassFileError::UnexpectedEof { offset: self.pos })?;
        self.pos += 1;
        Ok(b)
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    fn read_u16(&mut self) -> Result<u16> {
        let end = self.pos + 2;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or(ClassFileError::UnexpectedEof { offset: self.pos })?;
        self.pos = end;
        Ok(u16::from_be_bytes([slice[0], slice[1]]))
    }

    fn read_i16(&mut self) -> Result<i16> {
        Ok(self.read_u16()? as i16)
    }

    fn read_i32(&mut self) -> Result<i32> {
        let end = self.pos + 4;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or(ClassFileError::UnexpectedEof { offset: self.pos })?;
        self.pos = end;
        Ok(i32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }
}

fn rel_target(pc: u32, offset: i32) -> Result<u32> {
    let target = (pc as i64) + (offset as i64);
    u32::try_from(target).map_err(|_| {
        ClassFileError::Malformed(format!(
            "branch target {target} out of range from pc {pc} offset {offset}"
        ))
    })
}

pub fn decode_bytecode(bytes: &[u8]) -> Result<Vec<DecodedInstruction>> {
    let mut r = Reader::new(bytes);
    let mut out = Vec::new();

    while r.pos < bytes.len() {
        let pc = r.pos as u32;
        let opcode = r.read_u8()?;
        let op = match opcode {
            0x00 => Instruction::Nop,
            0x01 => Instruction::AConstNull,
            0x02 => Instruction::IConst(-1),
            0x03 => Instruction::IConst(0),
            0x04 => Instruction::IConst(1),
            0x05 => Instruction::IConst(2),
            0x06 => Instruction::IConst(3),
            0x07 => Instruction::IConst(4),
            0x08 => Instruction::IConst(5),
            0x09 => Instruction::LConst(0),
            0x0A => Instruction::LConst(1),
            0x0B => Instruction::FConst(0),
            0x0C => Instruction::FConst(1),
            0x0D => Instruction::FConst(2),
            0x0E => Instruction::DConst(0),
            0x0F => Instruction::DConst(1),
            0x10 => Instruction::Bipush(r.read_i8()?),
            0x11 => Instruction::Sipush(r.read_i16()?),
            0x12 => Instruction::Ldc(r.read_u8()? as u16),
            0x13 => Instruction::Ldc(r.read_u16()?),
            0x14 => Instruction::Ldc2W(r.read_u16()?),

            0x15 => Instruction::ILoad(r.read_u8()? as u16),
            0x16 => Instruction::LLoad(r.read_u8()? as u16),
            0x17 => Instruction::FLoad(r.read_u8()? as u16),
            0x18 => Instruction::DLoad(r.read_u8()? as u16),
            0x19 => Instruction::ALoad(r.read_u8()? as u16),
            0x1A..=0x1D => Instruction::ILoad((opcode - 0x1A) as u16),
            0x1E..=0x21 => Instruction::LLoad((opcode - 0x1E) as u16),
            0x22..=0x25 => Instruction::FLoad((opcode - 0x22) as u16),
            0x26..=0x29 => Instruction::DLoad((opcode - 0x26) as u16),
            0x2A..=0x2D => Instruction::ALoad((opcode - 0x2A) as u16),

            0x2E => Instruction::IALoad,
            0x2F => Instruction::LALoad,
            0x30 => Instruction::FALoad,
            0x31 => Instruction::DALoad,
            0x32 => Instruction::AALoad,
            0x33 => Instruction::BALoad,
            0x34 => Instruction::CALoad,
            0x35 => Instruction::SALoad,

            0x36 => Instruction::IStore(r.read_u8()? as u16),
            0x37 => Instruction::LStore(r.read_u8()? as u16),
            0x38 => Instruction::FStore(r.read_u8()? as u16),
            0x39 => Instruction::DStore(r.read_u8()? as u16),
            0x3A => Instruction::AStore(r.read_u8()? as u16),
            0x3B..=0x3E => Instruction::IStore((opcode - 0x3B) as u16),
            0x3F..=0x42 => Instruction::LStore((opcode - 0x3F) as u16),
            0x43..=0x46 => Instruction::FStore((opcode - 0x43) as u16),
            0x47..=0x4A => Instruction::DStore((opcode - 0x47) as u16),
            0x4B..=0x4E => Instruction::AStore((opcode - 0x4B) as u16),

            0x4F => Instruction::IAStore,
            0x50 => Instruction::LAStore,
            0x51 => Instruction::FAStore,
            0x52 => Instruction::DAStore,
            0x53 => Instruction::AAStore,
            0x54 => Instruction::BAStore,
            0x55 => Instruction::CAStore,
            0x56 => Instruction::SAStore,

            0x57 => Instruction::Pop,
            0x58 => Instruction::Pop2,
            0x59 => Instruction::Dup,
            0x5A => Instruction::DupX1,
            0x5B => Instruction::DupX2,
            0x5C => Instruction::Dup2,
            0x5D => Instruction::Dup2X1,
            0x5E => Instruction::Dup2X2,
            0x5F => Instruction::Swap,

            0x60 => Instruction::IAdd,
            0x61 => Instruction::LAdd,
            0x62 => Instruction::FAdd,
            0x63 => Instruction::DAdd,
            0x64 => Instruction::ISub,
            0x65 => Instruction::LSub,
            0x66 => Instruction::FSub,
            0x67 => Instruction::DSub,
            0x68 => Instruction::IMul,
            0x69 => Instruction::LMul,
            0x6A => Instruction::FMul,
            0x6B => Instruction::DMul,
            0x6C => Instruction::IDiv,
            0x6D => Instruction::LDiv,
            0x6E => Instruction::FDiv,
            0x6F => Instruction::DDiv,
            0x70 => Instruction::IRem,
            0x71 => Instruction::LRem,
            0x72 => Instruction::FRem,
            0x73 => Instruction::DRem,
            0x74 => Instruction::INeg,
            0x75 => Instruction::LNeg,
            0x76 => Instruction::FNeg,
            0x77 => Instruction::DNeg,

            0x78 => Instruction::IShl,
            0x79 => Instruction::LShl,
            0x7A => Instruction::IShr,
            0x7B => Instruction::LShr,
            0x7C => Instruction::IUShr,
            0x7D => Instruction::LUShr,
            0x7E => Instruction::IAnd,
            0x7F => Instruction::LAnd,
            0x80 => Instruction::IOr,
            0x81 => Instruction::LOr,
            0x82 => Instruction::IXor,
            0x83 => Instruction::LXor,
            0x84 => Instruction::IInc {
                index: r.read_u8()? as u16,
                delta: r.read_i8()? as i16,
            },

            0x85 => Instruction::I2L,
            0x86 => Instruction::I2F,
            0x87 => Instruction::I2D,
            0x88 => Instruction::L2I,
            0x89 => Instruction::L2F,
            0x8A => Instruction::L2D,
            0x8B => Instruction::F2I,
            0x8C => Instruction::F2L,
            0x8D => Instruction::F2D,
            0x8E => Instruction::D2I,
            0x8F => Instruction::D2L,
            0x90 => Instruction::D2F,
            0x91 => Instruction::I2B,
            0x92 => Instruction::I2C,
            0x93 => Instruction::I2S,

            0x94 => Instruction::LCmp,
            0x95 => Instruction::FCmpL,
            0x96 => Instruction::FCmpG,
            0x97 => Instruction::DCmpL,
            0x98 => Instruction::DCmpG,

            0x99 => Instruction::IfEq(rel_target(pc, r.read_i16()? as i32)?),
            0x9A => Instruction::IfNe(rel_target(pc, r.read_i16()? as i32)?),
            0x9B => Instruction::IfLt(rel_target(pc, r.read_i16()? as i32)?),
            0x9C => Instruction::IfGe(rel_target(pc, r.read_i16()? as i32)?),
            0x9D => Instruction::IfGt(rel_target(pc, r.read_i16()? as i32)?),
            0x9E => Instruction::IfLe(rel_target(pc, r.read_i16()? as i32)?),
            0x9F => Instruction::IfICmpEq(rel_target(pc, r.read_i16()? as i32)?),
            0xA0 => Instruction::IfICmpNe(rel_target(pc, r.read_i16()? as i32)?),
            0xA1 => Instruction::IfICmpLt(rel_target(pc, r.read_i16()? as i32)?),
            0xA2 => Instruction::IfICmpGe(rel_target(pc, r.read_i16()? as i32)?),
            0xA3 => Instruction::IfICmpGt(rel_target(pc, r.read_i16()? as i32)?),
            0xA4 => Instruction::IfICmpLe(rel_target(pc, r.read_i16()? as i32)?),
            0xA5 => Instruction::IfACmpEq(rel_target(pc, r.read_i16()? as i32)?),
            0xA6 => Instruction::IfACmpNe(rel_target(pc, r.read_i16()? as i32)?),
            0xA7 => Instruction::Goto(rel_target(pc, r.read_i16()? as i32)?),
            0xA8 => Instruction::Jsr(rel_target(pc, r.read_i16()? as i32)?),
            0xA9 => Instruction::Ret(r.read_u8()? as u16),

            0xAA => {
                let pad = (4 - (r.pos % 4)) % 4;
                for _ in 0..pad {
                    let _ = r.read_u8()?;
                }
                let default = rel_target(pc, r.read_i32()?)?;
                let low = r.read_i32()?;
                let high = r.read_i32()?;
                if high < low {
                    return Err(ClassFileError::Malformed(format!(
                        "tableswitch high ({high}) < low ({low}) at pc {pc}"
                    )));
                }
                let count = (high as i64 - low as i64 + 1) as usize;
                let mut targets = Vec::with_capacity(count);
                for _ in 0..count {
                    targets.push(rel_target(pc, r.read_i32()?)?);
                }
                Instruction::TableSwitch {
                    default,
                    low,
                    high,
                    targets,
                }
            }
            0xAB => {
                let pad = (4 - (r.pos % 4)) % 4;
                for _ in 0..pad {
                    let _ = r.read_u8()?;
                }
                let default = rel_target(pc, r.read_i32()?)?;
                let npairs = r.read_i32()?;
                if npairs < 0 {
                    return Err(ClassFileError::Malformed(format!(
                        "lookupswitch negative npairs ({npairs}) at pc {pc}"
                    )));
                }
                let mut pairs = Vec::with_capacity(npairs as usize);
                for _ in 0..npairs {
                    let key = r.read_i32()?;
                    let target = rel_target(pc, r.read_i32()?)?;
                    pairs.push((key, target));
                }
                Instruction::LookupSwitch { default, pairs }
            }

            0xAC => Instruction::IReturn,
            0xAD => Instruction::LReturn,
            0xAE => Instruction::FReturn,
            0xAF => Instruction::DReturn,
            0xB0 => Instruction::AReturn,
            0xB1 => Instruction::Return,

            0xB2 => Instruction::GetStatic(r.read_u16()?),
            0xB3 => Instruction::PutStatic(r.read_u16()?),
            0xB4 => Instruction::GetField(r.read_u16()?),
            0xB5 => Instruction::PutField(r.read_u16()?),

            0xB6 => Instruction::InvokeVirtual(r.read_u16()?),
            0xB7 => Instruction::InvokeSpecial(r.read_u16()?),
            0xB8 => Instruction::InvokeStatic(r.read_u16()?),
            0xB9 => {
                let index = r.read_u16()?;
                let count = r.read_u8()?;
                let _zero = r.read_u8()?;
                Instruction::InvokeInterface { index, count }
            }
            0xBA => {
                let index = r.read_u16()?;
                let _zero = r.read_u16()?;
                Instruction::InvokeDynamic(index)
            }

            0xBB => Instruction::New(r.read_u16()?),
            0xBC => {
                let atype = r.read_u8()?;
                let ty = NewArrayType::from_atype(atype).ok_or_else(|| {
                    ClassFileError::Malformed(format!("invalid newarray atype {atype} at pc {pc}"))
                })?;
                Instruction::NewArray(ty)
            }
            0xBD => Instruction::ANewArray(r.read_u16()?),
            0xBE => Instruction::ArrayLength,
            0xBF => Instruction::AThrow,
            0xC0 => Instruction::CheckCast(r.read_u16()?),
            0xC1 => Instruction::InstanceOf(r.read_u16()?),
            0xC2 => Instruction::MonitorEnter,
            0xC3 => Instruction::MonitorExit,
            0xC4 => {
                let wide_op = r.read_u8()?;
                match wide_op {
                    0x15 => Instruction::ILoad(r.read_u16()?),
                    0x16 => Instruction::LLoad(r.read_u16()?),
                    0x17 => Instruction::FLoad(r.read_u16()?),
                    0x18 => Instruction::DLoad(r.read_u16()?),
                    0x19 => Instruction::ALoad(r.read_u16()?),
                    0x36 => Instruction::IStore(r.read_u16()?),
                    0x37 => Instruction::LStore(r.read_u16()?),
                    0x38 => Instruction::FStore(r.read_u16()?),
                    0x39 => Instruction::DStore(r.read_u16()?),
                    0x3A => Instruction::AStore(r.read_u16()?),
                    0xA9 => Instruction::Ret(r.read_u16()?),
                    0x84 => Instruction::IInc {
                        index: r.read_u16()?,
                        delta: r.read_i16()?,
                    },
                    _ => {
                        return Err(ClassFileError::InvalidWideOpcode {
                            pc,
                            opcode: wide_op,
                        });
                    }
                }
            }
            0xC5 => {
                let index = r.read_u16()?;
                let dimensions = r.read_u8()?;
                Instruction::MultiANewArray { index, dimensions }
            }
            0xC6 => Instruction::IfNull(rel_target(pc, r.read_i16()? as i32)?),
            0xC7 => Instruction::IfNonNull(rel_target(pc, r.read_i16()? as i32)?),
            0xC8 => Instruction::Goto(rel_target(pc, r.read_i32()?)?),
            0xC9 => Instruction::Jsr(rel_target(pc, r.read_i32()?)?),

            _ => return Err(ClassFileError::InvalidOpcode { pc, opcode }),
        };

        let len = (r.pos as u32) - pc;
        out.push(DecodedInstruction { pc, len, op });
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_basic_and_wide_and_switch() {
        // pc 0: iconst_0 (0x03)
        // pc 1: tableswitch (0xAA), pad 2 bytes -> offset 4
        //       default = +20 (target 21), low = 1, high = 2, targets: +16 (17), +20 (21)
        // pc 24: wide iinc 300, -5
        // pc 30: return
        let mut code = vec![0x03, 0xAA, 0x00, 0x00];
        code.extend_from_slice(&20i32.to_be_bytes());
        code.extend_from_slice(&1i32.to_be_bytes());
        code.extend_from_slice(&2i32.to_be_bytes());
        code.extend_from_slice(&16i32.to_be_bytes());
        code.extend_from_slice(&20i32.to_be_bytes());
        code.extend_from_slice(&[0xC4, 0x84]);
        code.extend_from_slice(&300u16.to_be_bytes());
        code.extend_from_slice(&(-5i16).to_be_bytes());
        code.push(0xB1);

        let insns = decode_bytecode(&code).unwrap();
        assert_eq!(insns.len(), 4);
        assert_eq!(insns[0].op, Instruction::IConst(0));
        assert_eq!(
            insns[1].op,
            Instruction::TableSwitch {
                default: 21,
                low: 1,
                high: 2,
                targets: vec![17, 21]
            }
        );
        assert_eq!(
            insns[2].op,
            Instruction::IInc {
                index: 300,
                delta: -5
            }
        );
        assert_eq!(insns[3].op, Instruction::Return);
    }
}
