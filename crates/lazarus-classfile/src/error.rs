use thiserror::Error;

#[derive(Debug, Error)]
pub enum ClassFileError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("ZIP archive error: {0}")]
    Zip(#[from] zip::result::ZipError),

    #[error("invalid classfile magic: 0x{0:08X} (expected 0xCAFEBABE)")]
    InvalidMagic(u32),

    #[error("unexpected end of classfile data at offset {offset}")]
    UnexpectedEof { offset: usize },

    #[error("invalid constant pool tag {tag} at entry #{index}")]
    InvalidConstantTag { index: u16, tag: u8 },

    #[error("invalid constant pool index #{index} (expected {expected})")]
    InvalidConstantIndex { index: u16, expected: &'static str },

    #[error("invalid JVM descriptor: {0}")]
    InvalidDescriptor(String),

    #[error("invalid JVM opcode 0x{opcode:02X} at pc {pc}")]
    InvalidOpcode { pc: u32, opcode: u8 },

    #[error("invalid wide opcode 0x{opcode:02X} at pc {pc}")]
    InvalidWideOpcode { pc: u32, opcode: u8 },

    #[error("malformed classfile: {0}")]
    Malformed(String),
}

pub type Result<T> = std::result::Result<T, ClassFileError>;
