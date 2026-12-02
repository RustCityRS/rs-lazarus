use serde::{Deserialize, Serialize};

use crate::bytecode::{DecodedInstruction, decode_bytecode};
use crate::error::{ClassFileError, Result};
use crate::mutf8::decode_mutf8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AccessFlags(pub u16);

impl AccessFlags {
    pub const PUBLIC: u16 = 0x0001;
    pub const PRIVATE: u16 = 0x0002;
    pub const PROTECTED: u16 = 0x0004;
    pub const STATIC: u16 = 0x0008;
    pub const FINAL: u16 = 0x0010;
    pub const SUPER_OR_SYNCHRONIZED: u16 = 0x0020;
    pub const VOLATILE_OR_BRIDGE: u16 = 0x0040;
    pub const TRANSIENT_OR_VARARGS: u16 = 0x0080;
    pub const NATIVE: u16 = 0x0100;
    pub const INTERFACE: u16 = 0x0200;
    pub const ABSTRACT: u16 = 0x0400;
    pub const STRICT: u16 = 0x0800;
    pub const SYNTHETIC: u16 = 0x1000;
    pub const ANNOTATION: u16 = 0x2000;
    pub const ENUM: u16 = 0x4000;

    pub fn has(self, mask: u16) -> bool {
        (self.0 & mask) != 0
    }

    pub fn is_public(self) -> bool {
        self.has(Self::PUBLIC)
    }
    pub fn is_private(self) -> bool {
        self.has(Self::PRIVATE)
    }
    pub fn is_protected(self) -> bool {
        self.has(Self::PROTECTED)
    }
    pub fn is_static(self) -> bool {
        self.has(Self::STATIC)
    }
    pub fn is_final(self) -> bool {
        self.has(Self::FINAL)
    }
    pub fn is_native(self) -> bool {
        self.has(Self::NATIVE)
    }
    pub fn is_interface(self) -> bool {
        self.has(Self::INTERFACE)
    }
    pub fn is_abstract(self) -> bool {
        self.has(Self::ABSTRACT)
    }
    pub fn is_synthetic(self) -> bool {
        self.has(Self::SYNTHETIC)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConstantPoolEntry {
    /// Unused slot 0 or slot immediately after `Long`/`Double`.
    Placeholder,
    Utf8(String),
    Integer(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    Class {
        name_index: u16,
    },
    String {
        string_index: u16,
    },
    Fieldref {
        class_index: u16,
        name_and_type_index: u16,
    },
    Methodref {
        class_index: u16,
        name_and_type_index: u16,
    },
    InterfaceMethodref {
        class_index: u16,
        name_and_type_index: u16,
    },
    NameAndType {
        name_index: u16,
        descriptor_index: u16,
    },
    MethodHandle {
        reference_kind: u8,
        reference_index: u16,
    },
    MethodType {
        descriptor_index: u16,
    },
    Dynamic {
        bootstrap_method_attr_index: u16,
        name_and_type_index: u16,
    },
    InvokeDynamic {
        bootstrap_method_attr_index: u16,
        name_and_type_index: u16,
    },
    Module {
        name_index: u16,
    },
    Package {
        name_index: u16,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MemberRef {
    pub owner: String,
    pub name: String,
    pub descriptor: String,
    pub is_interface: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConstantPool {
    pub entries: Vec<ConstantPoolEntry>,
}

impl ConstantPool {
    pub fn get(&self, index: u16) -> Option<&ConstantPoolEntry> {
        self.entries.get(index as usize)
    }

    pub fn utf8(&self, index: u16) -> Result<&str> {
        match self.get(index) {
            Some(ConstantPoolEntry::Utf8(s)) => Ok(s.as_str()),
            _ => Err(ClassFileError::InvalidConstantIndex {
                index,
                expected: "Utf8",
            }),
        }
    }

    pub fn class_name(&self, index: u16) -> Result<&str> {
        match self.get(index) {
            Some(ConstantPoolEntry::Class { name_index }) => self.utf8(*name_index),
            _ => Err(ClassFileError::InvalidConstantIndex {
                index,
                expected: "Class",
            }),
        }
    }

    pub fn name_and_type(&self, index: u16) -> Result<(&str, &str)> {
        match self.get(index) {
            Some(ConstantPoolEntry::NameAndType {
                name_index,
                descriptor_index,
            }) => Ok((self.utf8(*name_index)?, self.utf8(*descriptor_index)?)),
            _ => Err(ClassFileError::InvalidConstantIndex {
                index,
                expected: "NameAndType",
            }),
        }
    }

    pub fn field_ref(&self, index: u16) -> Result<MemberRef> {
        match self.get(index) {
            Some(ConstantPoolEntry::Fieldref {
                class_index,
                name_and_type_index,
            }) => {
                let owner = self.class_name(*class_index)?.to_string();
                let (name, descriptor) = self.name_and_type(*name_and_type_index)?;
                Ok(MemberRef {
                    owner,
                    name: name.to_string(),
                    descriptor: descriptor.to_string(),
                    is_interface: false,
                })
            }
            _ => Err(ClassFileError::InvalidConstantIndex {
                index,
                expected: "Fieldref",
            }),
        }
    }

    pub fn method_ref(&self, index: u16) -> Result<MemberRef> {
        match self.get(index) {
            Some(ConstantPoolEntry::Methodref {
                class_index,
                name_and_type_index,
            }) => {
                let owner = self.class_name(*class_index)?.to_string();
                let (name, descriptor) = self.name_and_type(*name_and_type_index)?;
                Ok(MemberRef {
                    owner,
                    name: name.to_string(),
                    descriptor: descriptor.to_string(),
                    is_interface: false,
                })
            }
            Some(ConstantPoolEntry::InterfaceMethodref {
                class_index,
                name_and_type_index,
            }) => {
                let owner = self.class_name(*class_index)?.to_string();
                let (name, descriptor) = self.name_and_type(*name_and_type_index)?;
                Ok(MemberRef {
                    owner,
                    name: name.to_string(),
                    descriptor: descriptor.to_string(),
                    is_interface: true,
                })
            }
            _ => Err(ClassFileError::InvalidConstantIndex {
                index,
                expected: "Methodref|InterfaceMethodref",
            }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ConstantValue {
    Integer(i32),
    Float(f32),
    Long(i64),
    Double(f64),
    String(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldInfo {
    pub access_flags: AccessFlags,
    pub name: String,
    pub descriptor: String,
    pub constant_value: Option<ConstantValue>,
    pub signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExceptionEntry {
    pub start_pc: u16,
    pub end_pc: u16,
    pub handler_pc: u16,
    /// `None` means `finally` / catch-all (`catch_type == 0`).
    pub catch_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineNumberEntry {
    pub start_pc: u16,
    pub line_number: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalVariableEntry {
    pub start_pc: u16,
    pub length: u16,
    pub name: String,
    pub descriptor: String,
    pub index: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeAttribute {
    pub max_stack: u16,
    pub max_locals: u16,
    pub raw_code: Vec<u8>,
    pub instructions: Vec<DecodedInstruction>,
    pub exception_table: Vec<ExceptionEntry>,
    pub line_numbers: Vec<LineNumberEntry>,
    pub local_variables: Vec<LocalVariableEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MethodInfo {
    pub access_flags: AccessFlags,
    pub name: String,
    pub descriptor: String,
    pub code: Option<CodeAttribute>,
    pub exceptions: Vec<String>,
    pub signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InnerClassEntry {
    pub inner_class: String,
    pub outer_class: Option<String>,
    pub inner_name: Option<String>,
    pub access_flags: AccessFlags,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassFile {
    pub minor_version: u16,
    pub major_version: u16,
    pub constant_pool: ConstantPool,
    pub access_flags: AccessFlags,
    pub this_class: String,
    pub super_class: Option<String>,
    pub interfaces: Vec<String>,
    pub fields: Vec<FieldInfo>,
    pub methods: Vec<MethodInfo>,
    pub source_file: Option<String>,
    pub signature: Option<String>,
    pub inner_classes: Vec<InnerClassEntry>,
}

impl ClassFile {
    pub fn java_version_label(&self) -> String {
        match (self.major_version, self.minor_version) {
            (45, m) => format!("Java 1.1 (45.{m})"),
            (46, m) => format!("Java 1.2 (46.{m})"),
            (47, m) => format!("Java 1.3 (47.{m})"),
            (48, m) => format!("Java 1.4 (48.{m})"),
            (49, m) => format!("Java 5 (49.{m})"),
            (50, m) => format!("Java 6 (50.{m})"),
            (51, m) => format!("Java 7 (51.{m})"),
            (52, m) => format!("Java 8 (52.{m})"),
            (maj, min) => format!("Java class {maj}.{min}"),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let mut r = ByteReader::new(bytes);
        let magic = r.read_u32()?;
        if magic != 0xCAFE_BABE {
            return Err(ClassFileError::InvalidMagic(magic));
        }

        let minor_version = r.read_u16()?;
        let major_version = r.read_u16()?;
        let constant_pool = parse_constant_pool(&mut r)?;

        let access_flags = AccessFlags(r.read_u16()?);
        let this_idx = r.read_u16()?;
        let this_class = constant_pool.class_name(this_idx)?.to_string();

        let super_idx = r.read_u16()?;
        let super_class = if super_idx == 0 {
            None
        } else {
            Some(constant_pool.class_name(super_idx)?.to_string())
        };

        let interfaces_count = r.read_u16()? as usize;
        let mut interfaces = Vec::with_capacity(interfaces_count);
        for _ in 0..interfaces_count {
            let idx = r.read_u16()?;
            interfaces.push(constant_pool.class_name(idx)?.to_string());
        }

        let fields_count = r.read_u16()? as usize;
        let mut fields = Vec::with_capacity(fields_count);
        for _ in 0..fields_count {
            fields.push(parse_field(&mut r, &constant_pool)?);
        }

        let methods_count = r.read_u16()? as usize;
        let mut methods = Vec::with_capacity(methods_count);
        for _ in 0..methods_count {
            methods.push(parse_method(&mut r, &constant_pool)?);
        }

        let mut source_file = None;
        let mut signature = None;
        let mut inner_classes = Vec::new();

        let attrs_count = r.read_u16()? as usize;
        for _ in 0..attrs_count {
            let name_idx = r.read_u16()?;
            let len = r.read_u32()? as usize;
            let data = r.read_bytes(len)?;
            let attr_name = constant_pool.utf8(name_idx).unwrap_or("");
            match attr_name {
                "SourceFile" if data.len() == 2 => {
                    let idx = u16::from_be_bytes([data[0], data[1]]);
                    source_file = constant_pool.utf8(idx).ok().map(str::to_string);
                }
                "Signature" if data.len() == 2 => {
                    let idx = u16::from_be_bytes([data[0], data[1]]);
                    signature = constant_pool.utf8(idx).ok().map(str::to_string);
                }
                "InnerClasses" => {
                    if let Ok(entries) = parse_inner_classes(data, &constant_pool) {
                        inner_classes = entries;
                    }
                }
                _ => {}
            }
        }

        Ok(ClassFile {
            minor_version,
            major_version,
            constant_pool,
            access_flags,
            this_class,
            super_class,
            interfaces,
            fields,
            methods,
            source_file,
            signature,
            inner_classes,
        })
    }
}

struct ByteReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ByteReader<'a> {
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

    fn read_u16(&mut self) -> Result<u16> {
        let s = self.read_bytes(2)?;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }

    fn read_u32(&mut self) -> Result<u32> {
        let s = self.read_bytes(4)?;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn read_i32(&mut self) -> Result<i32> {
        Ok(self.read_u32()? as i32)
    }

    fn read_i64(&mut self) -> Result<i64> {
        let s = self.read_bytes(8)?;
        Ok(i64::from_be_bytes([
            s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
        ]))
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(ClassFileError::UnexpectedEof { offset: self.pos })?;
        let s = self
            .bytes
            .get(self.pos..end)
            .ok_or(ClassFileError::UnexpectedEof { offset: self.pos })?;
        self.pos = end;
        Ok(s)
    }
}

fn parse_constant_pool(r: &mut ByteReader<'_>) -> Result<ConstantPool> {
    let count = r.read_u16()? as usize;
    let mut entries = Vec::with_capacity(count);
    entries.push(ConstantPoolEntry::Placeholder);

    let mut i = 1usize;
    while i < count {
        let tag = r.read_u8()?;
        let entry = match tag {
            1 => {
                let len = r.read_u16()? as usize;
                let raw = r.read_bytes(len)?;
                ConstantPoolEntry::Utf8(decode_mutf8(raw))
            }
            3 => ConstantPoolEntry::Integer(r.read_i32()?),
            4 => ConstantPoolEntry::Float(f32::from_bits(r.read_u32()?)),
            5 => {
                let v = r.read_i64()?;
                entries.push(ConstantPoolEntry::Long(v));
                entries.push(ConstantPoolEntry::Placeholder);
                i += 2;
                continue;
            }
            6 => {
                let bits = r.read_i64()? as u64;
                entries.push(ConstantPoolEntry::Double(f64::from_bits(bits)));
                entries.push(ConstantPoolEntry::Placeholder);
                i += 2;
                continue;
            }
            7 => ConstantPoolEntry::Class {
                name_index: r.read_u16()?,
            },
            8 => ConstantPoolEntry::String {
                string_index: r.read_u16()?,
            },
            9 => ConstantPoolEntry::Fieldref {
                class_index: r.read_u16()?,
                name_and_type_index: r.read_u16()?,
            },
            10 => ConstantPoolEntry::Methodref {
                class_index: r.read_u16()?,
                name_and_type_index: r.read_u16()?,
            },
            11 => ConstantPoolEntry::InterfaceMethodref {
                class_index: r.read_u16()?,
                name_and_type_index: r.read_u16()?,
            },
            12 => ConstantPoolEntry::NameAndType {
                name_index: r.read_u16()?,
                descriptor_index: r.read_u16()?,
            },
            15 => ConstantPoolEntry::MethodHandle {
                reference_kind: r.read_u8()?,
                reference_index: r.read_u16()?,
            },
            16 => ConstantPoolEntry::MethodType {
                descriptor_index: r.read_u16()?,
            },
            17 => ConstantPoolEntry::Dynamic {
                bootstrap_method_attr_index: r.read_u16()?,
                name_and_type_index: r.read_u16()?,
            },
            18 => ConstantPoolEntry::InvokeDynamic {
                bootstrap_method_attr_index: r.read_u16()?,
                name_and_type_index: r.read_u16()?,
            },
            19 => ConstantPoolEntry::Module {
                name_index: r.read_u16()?,
            },
            20 => ConstantPoolEntry::Package {
                name_index: r.read_u16()?,
            },
            _ => {
                return Err(ClassFileError::InvalidConstantTag {
                    index: i as u16,
                    tag,
                });
            }
        };
        entries.push(entry);
        i += 1;
    }

    Ok(ConstantPool { entries })
}

fn parse_field(r: &mut ByteReader<'_>, cp: &ConstantPool) -> Result<FieldInfo> {
    let access_flags = AccessFlags(r.read_u16()?);
    let name = cp.utf8(r.read_u16()?)?.to_string();
    let descriptor = cp.utf8(r.read_u16()?)?.to_string();
    let attrs_count = r.read_u16()? as usize;

    let mut constant_value = None;
    let mut signature = None;

    for _ in 0..attrs_count {
        let name_idx = r.read_u16()?;
        let len = r.read_u32()? as usize;
        let data = r.read_bytes(len)?;
        let attr_name = cp.utf8(name_idx).unwrap_or("");
        match attr_name {
            "ConstantValue" if data.len() == 2 => {
                let idx = u16::from_be_bytes([data[0], data[1]]);
                constant_value = match cp.get(idx) {
                    Some(ConstantPoolEntry::Integer(v)) => Some(ConstantValue::Integer(*v)),
                    Some(ConstantPoolEntry::Float(v)) => Some(ConstantValue::Float(*v)),
                    Some(ConstantPoolEntry::Long(v)) => Some(ConstantValue::Long(*v)),
                    Some(ConstantPoolEntry::Double(v)) => Some(ConstantValue::Double(*v)),
                    Some(ConstantPoolEntry::String { string_index }) => cp
                        .utf8(*string_index)
                        .ok()
                        .map(|s| ConstantValue::String(s.to_string())),
                    _ => None,
                };
            }
            "Signature" if data.len() == 2 => {
                let idx = u16::from_be_bytes([data[0], data[1]]);
                signature = cp.utf8(idx).ok().map(str::to_string);
            }
            _ => {}
        }
    }

    Ok(FieldInfo {
        access_flags,
        name,
        descriptor,
        constant_value,
        signature,
    })
}

fn parse_method(r: &mut ByteReader<'_>, cp: &ConstantPool) -> Result<MethodInfo> {
    let access_flags = AccessFlags(r.read_u16()?);
    let name = cp.utf8(r.read_u16()?)?.to_string();
    let descriptor = cp.utf8(r.read_u16()?)?.to_string();
    let attrs_count = r.read_u16()? as usize;

    let mut code = None;
    let mut exceptions = Vec::new();
    let mut signature = None;

    for _ in 0..attrs_count {
        let name_idx = r.read_u16()?;
        let len = r.read_u32()? as usize;
        let data = r.read_bytes(len)?;
        let attr_name = cp.utf8(name_idx).unwrap_or("");
        match attr_name {
            "Code" => {
                code = Some(parse_code_attr(data, cp)?);
            }
            "Exceptions" => {
                let mut er = ByteReader::new(data);
                if let Ok(num) = er.read_u16() {
                    for _ in 0..num {
                        if let Ok(idx) = er.read_u16()
                            && let Ok(cls) = cp.class_name(idx)
                        {
                            exceptions.push(cls.to_string());
                        }
                    }
                }
            }
            "Signature" if data.len() == 2 => {
                let idx = u16::from_be_bytes([data[0], data[1]]);
                signature = cp.utf8(idx).ok().map(str::to_string);
            }
            _ => {}
        }
    }

    Ok(MethodInfo {
        access_flags,
        name,
        descriptor,
        code,
        exceptions,
        signature,
    })
}

fn parse_code_attr(data: &[u8], cp: &ConstantPool) -> Result<CodeAttribute> {
    let mut r = ByteReader::new(data);
    let max_stack = r.read_u16()?;
    let max_locals = r.read_u16()?;
    let code_len = r.read_u32()? as usize;
    let raw_code = r.read_bytes(code_len)?.to_vec();
    let instructions = decode_bytecode(&raw_code)?;

    let ex_len = r.read_u16()? as usize;
    let mut exception_table = Vec::with_capacity(ex_len);
    for _ in 0..ex_len {
        let start_pc = r.read_u16()?;
        let end_pc = r.read_u16()?;
        let handler_pc = r.read_u16()?;
        let catch_idx = r.read_u16()?;
        let catch_type = if catch_idx == 0 {
            None
        } else {
            Some(cp.class_name(catch_idx)?.to_string())
        };
        exception_table.push(ExceptionEntry {
            start_pc,
            end_pc,
            handler_pc,
            catch_type,
        });
    }

    let mut line_numbers = Vec::new();
    let mut local_variables = Vec::new();
    let sub_attrs = r.read_u16()? as usize;
    for _ in 0..sub_attrs {
        let name_idx = r.read_u16()?;
        let len = r.read_u32()? as usize;
        let sub_data = r.read_bytes(len)?;
        let attr_name = cp.utf8(name_idx).unwrap_or("");
        match attr_name {
            "LineNumberTable" => {
                let mut sr = ByteReader::new(sub_data);
                if let Ok(n) = sr.read_u16() {
                    for _ in 0..n {
                        if let (Ok(start_pc), Ok(line_number)) = (sr.read_u16(), sr.read_u16()) {
                            line_numbers.push(LineNumberEntry {
                                start_pc,
                                line_number,
                            });
                        }
                    }
                }
            }
            "LocalVariableTable" => {
                let mut sr = ByteReader::new(sub_data);
                if let Ok(n) = sr.read_u16() {
                    for _ in 0..n {
                        if let (Ok(start_pc), Ok(length), Ok(ni), Ok(di), Ok(index)) = (
                            sr.read_u16(),
                            sr.read_u16(),
                            sr.read_u16(),
                            sr.read_u16(),
                            sr.read_u16(),
                        ) && let (Ok(name), Ok(descriptor)) = (cp.utf8(ni), cp.utf8(di))
                        {
                            local_variables.push(LocalVariableEntry {
                                start_pc,
                                length,
                                name: name.to_string(),
                                descriptor: descriptor.to_string(),
                                index,
                            });
                        }
                    }
                }
            }
            _ => {}
        }
    }

    Ok(CodeAttribute {
        max_stack,
        max_locals,
        raw_code,
        instructions,
        exception_table,
        line_numbers,
        local_variables,
    })
}

fn parse_inner_classes(data: &[u8], cp: &ConstantPool) -> Result<Vec<InnerClassEntry>> {
    let mut r = ByteReader::new(data);
    let count = r.read_u16()? as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let inner_idx = r.read_u16()?;
        let outer_idx = r.read_u16()?;
        let name_idx = r.read_u16()?;
        let access_flags = AccessFlags(r.read_u16()?);

        let inner_class = cp.class_name(inner_idx)?.to_string();
        let outer_class = if outer_idx == 0 {
            None
        } else {
            cp.class_name(outer_idx).ok().map(str::to_string)
        };
        let inner_name = if name_idx == 0 {
            None
        } else {
            cp.utf8(name_idx).ok().map(str::to_string)
        };
        out.push(InnerClassEntry {
            inner_class,
            outer_class,
            inner_name,
            access_flags,
        });
    }
    Ok(out)
}
