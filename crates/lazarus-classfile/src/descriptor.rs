use serde::{Deserialize, Serialize};

use crate::error::{ClassFileError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BaseType {
    Byte,
    Char,
    Double,
    Float,
    Int,
    Long,
    Short,
    Boolean,
}

impl BaseType {
    pub fn slot_size(self) -> u8 {
        match self {
            BaseType::Long | BaseType::Double => 2,
            _ => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FieldType {
    Base(BaseType),
    Object(String),
    Array(Box<FieldType>),
}

impl FieldType {
    pub fn slot_size(&self) -> u8 {
        match self {
            FieldType::Base(b) => b.slot_size(),
            FieldType::Object(_) | FieldType::Array(_) => 1,
        }
    }

    /// Returns the internal class name referenced by this type, if any
    /// (unwrapping any array dimensions).
    pub fn referenced_class(&self) -> Option<&str> {
        match self {
            FieldType::Base(_) => None,
            FieldType::Object(name) => Some(name.as_str()),
            FieldType::Array(inner) => inner.referenced_class(),
        }
    }

    pub fn array_dims(&self) -> usize {
        match self {
            FieldType::Array(inner) => 1 + inner.array_dims(),
            _ => 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReturnType {
    Void,
    Type(FieldType),
}

impl ReturnType {
    pub fn referenced_class(&self) -> Option<&str> {
        match self {
            ReturnType::Void => None,
            ReturnType::Type(ty) => ty.referenced_class(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MethodDescriptor {
    pub params: Vec<FieldType>,
    pub ret: ReturnType,
}

impl MethodDescriptor {
    pub fn referenced_classes(&self) -> impl Iterator<Item = &str> {
        self.params
            .iter()
            .filter_map(FieldType::referenced_class)
            .chain(self.ret.referenced_class())
    }
}

pub fn parse_field_descriptor(desc: &str) -> Result<FieldType> {
    let (ty, rest) = parse_field_type(desc)?;
    if !rest.is_empty() {
        return Err(ClassFileError::InvalidDescriptor(desc.to_string()));
    }
    Ok(ty)
}

pub fn parse_method_descriptor(desc: &str) -> Result<MethodDescriptor> {
    let mut rest = desc
        .strip_prefix('(')
        .ok_or_else(|| ClassFileError::InvalidDescriptor(desc.to_string()))?;
    let mut params = Vec::new();
    while !rest.starts_with(')') {
        if rest.is_empty() {
            return Err(ClassFileError::InvalidDescriptor(desc.to_string()));
        }
        let (ty, next) = parse_field_type(rest)?;
        params.push(ty);
        rest = next;
    }
    let ret_str = &rest[1..];
    let ret = if ret_str == "V" {
        ReturnType::Void
    } else {
        ReturnType::Type(parse_field_descriptor(ret_str)?)
    };
    Ok(MethodDescriptor { params, ret })
}

fn parse_field_type(input: &str) -> Result<(FieldType, &str)> {
    let mut chars = input.chars();
    let first = chars
        .next()
        .ok_or_else(|| ClassFileError::InvalidDescriptor(input.to_string()))?;
    let rest = chars.as_str();

    match first {
        'B' => Ok((FieldType::Base(BaseType::Byte), rest)),
        'C' => Ok((FieldType::Base(BaseType::Char), rest)),
        'D' => Ok((FieldType::Base(BaseType::Double), rest)),
        'F' => Ok((FieldType::Base(BaseType::Float), rest)),
        'I' => Ok((FieldType::Base(BaseType::Int), rest)),
        'J' => Ok((FieldType::Base(BaseType::Long), rest)),
        'S' => Ok((FieldType::Base(BaseType::Short), rest)),
        'Z' => Ok((FieldType::Base(BaseType::Boolean), rest)),
        'L' => {
            let semi = rest
                .find(';')
                .ok_or_else(|| ClassFileError::InvalidDescriptor(input.to_string()))?;
            let class_name = rest[..semi].to_string();
            Ok((FieldType::Object(class_name), &rest[semi + 1..]))
        }
        '[' => {
            let (inner, next) = parse_field_type(rest)?;
            Ok((FieldType::Array(Box::new(inner)), next))
        }
        _ => Err(ClassFileError::InvalidDescriptor(input.to_string())),
    }
}

/// Extract the underlying internal class name from a `CONSTANT_Class` name,
/// which may be either an internal class name (`java/lang/String`) or an array
/// descriptor (`[Ljava/lang/String;`, `[[I`).
pub fn class_name_from_type_entry(raw: &str) -> Option<&str> {
    if raw.starts_with('[') {
        let stripped = raw.trim_start_matches('[');
        stripped.strip_prefix('L').and_then(|s| s.strip_suffix(';'))
    } else {
        Some(raw)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_method_descriptors() {
        let md = parse_method_descriptor("(I[BLjava/lang/String;J)[[Ljava/awt/Image;").unwrap();
        assert_eq!(md.params.len(), 4);
        assert_eq!(md.params[0], FieldType::Base(BaseType::Int));
        assert_eq!(
            md.params[1],
            FieldType::Array(Box::new(FieldType::Base(BaseType::Byte)))
        );
        assert_eq!(
            md.params[2],
            FieldType::Object("java/lang/String".to_string())
        );
        assert_eq!(md.params[3], FieldType::Base(BaseType::Long));
        assert_eq!(
            md.ret,
            ReturnType::Type(FieldType::Array(Box::new(FieldType::Array(Box::new(
                FieldType::Object("java/awt/Image".to_string())
            )))))
        );
        let refs: Vec<_> = md.referenced_classes().collect();
        assert_eq!(refs, vec!["java/lang/String", "java/awt/Image"]);
    }
}
