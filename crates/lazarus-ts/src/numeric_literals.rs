use lazarus_classfile::{BaseType, ConstantValue, FieldType};

use crate::{
    ImportCollector, default_value_for_field_type, format_int_mask, format_long_mask,
    quote_ts_string,
};

impl ImportCollector {
    fn java_constant(&mut self, owner: &str, field: &str) -> String {
        self.use_jdk_val(owner);
        format!("{}.{field}", self.jdk_value_symbol(owner))
    }

    fn int_limit(&mut self, value: i32, ty: BaseType) -> Option<String> {
        // The JVM represents byte, short and char as int on the operand stack. Only name
        // their limits when a descriptor or array element type distinguishes them.
        let (owner, field) = match (ty, value) {
            (BaseType::Byte, -128) => ("java/lang/Byte", "MIN_VALUE"),
            (BaseType::Byte, 127) => ("java/lang/Byte", "MAX_VALUE"),
            (BaseType::Short, -32768) => ("java/lang/Short", "MIN_VALUE"),
            (BaseType::Short, 32767) => ("java/lang/Short", "MAX_VALUE"),
            (BaseType::Char, 0) => ("java/lang/Character", "MIN_VALUE"),
            (BaseType::Char, 65535) => ("java/lang/Character", "MAX_VALUE"),
            (_, i32::MIN) => ("java/lang/Integer", "MIN_VALUE"),
            (_, i32::MAX) => ("java/lang/Integer", "MAX_VALUE"),
            _ => return None,
        };
        Some(self.java_constant(owner, field))
    }

    pub(super) fn int_literal(&mut self, value: i32, ty: BaseType) -> String {
        if ty == BaseType::Boolean {
            return (value != 0).to_string();
        }
        self.int_limit(value, ty)
            .unwrap_or_else(|| value.to_string())
    }

    pub(super) fn int_mask(&mut self, value: i32) -> String {
        self.int_limit(value, BaseType::Int)
            .unwrap_or_else(|| format_int_mask(value))
    }

    fn long_limit(&mut self, value: i64) -> Option<String> {
        let field = match value {
            i64::MIN => "MIN_VALUE",
            i64::MAX => "MAX_VALUE",
            -2147483648 => {
                return Some(self.widened_int_limit("MIN_VALUE", "integerMinValueAsLong"));
            }
            2147483647 => {
                return Some(self.widened_int_limit("MAX_VALUE", "integerMaxValueAsLong"));
            }
            _ => return None,
        };
        Some(self.java_constant("java/lang/Long", field))
    }

    /// javac can widen an int limit to a long at compile time. Convert it once per module,
    /// so using the named constant in a loop still reads a ready-made bigint.
    fn widened_int_limit(&mut self, field: &str, base_name: &str) -> String {
        let limit = self.java_constant("java/lang/Integer", field);
        let declaration = format!("BigInt({limit})");
        let mut name = base_name.to_string();
        while self.occupied_names.contains(&name)
            || self
                .module_decls
                .get(&name)
                .is_some_and(|d| d != &declaration)
        {
            name.push('$');
        }
        self.module_decls.entry(name.clone()).or_insert(declaration);
        name
    }

    pub(super) fn long_literal(&mut self, value: i64) -> String {
        self.long_limit(value)
            .unwrap_or_else(|| format!("{value}n"))
    }

    pub(super) fn long_mask(&mut self, value: i64) -> String {
        self.long_limit(value)
            .unwrap_or_else(|| format_long_mask(value))
    }

    pub(super) fn float_literal(&mut self, value: f32) -> String {
        self.floating_literal(f64::from(value), BaseType::Float)
    }

    pub(super) fn double_literal(&mut self, value: f64) -> String {
        self.floating_literal(value, BaseType::Double)
    }

    fn floating_literal(&mut self, value: f64, ty: BaseType) -> String {
        let (owner, max, min_normal, min) = if ty == BaseType::Float {
            (
                "java/lang/Float",
                f64::from(f32::MAX),
                f64::from(f32::MIN_POSITIVE),
                f64::from(f32::from_bits(1)),
            )
        } else {
            (
                "java/lang/Double",
                f64::MAX,
                f64::MIN_POSITIVE,
                f64::from_bits(1),
            )
        };
        let field = if value == max {
            "MAX_VALUE"
        } else if value == min_normal {
            "MIN_NORMAL"
        } else if value == min {
            "MIN_VALUE"
        } else if value == f64::INFINITY {
            "POSITIVE_INFINITY"
        } else if value == f64::NEG_INFINITY {
            "NEGATIVE_INFINITY"
        } else if value.is_nan() {
            "NaN"
        } else if value == -max {
            return format!("-{}", self.java_constant(owner, "MAX_VALUE"));
        } else if value == f64::from(i32::MAX) || value == f64::from(i32::MIN) {
            // javac folds widening an int constant into the floating-point constant pool.
            return self.int_literal(value as i32, BaseType::Int);
        } else if ty == BaseType::Double
            && (value.abs() == f64::from(f32::MAX)
                || value == f64::from(f32::MIN_POSITIVE)
                || value == f64::from(f32::from_bits(1)))
        {
            return self.float_literal(value as f32);
        } else {
            // Include the exact JVM float value when JavaScript parses this as a double.
            return value.to_string();
        };
        self.java_constant(owner, field)
    }

    pub(super) fn field_constant(
        &mut self,
        value: Option<&ConstantValue>,
        ft: &FieldType,
    ) -> String {
        match value {
            Some(ConstantValue::Integer(v)) => self.int_literal(*v, int_context(ft)),
            Some(ConstantValue::Long(v)) => self.long_literal(*v),
            Some(ConstantValue::Float(v)) => self.float_literal(*v),
            Some(ConstantValue::Double(v)) => self.double_literal(*v),
            Some(ConstantValue::String(s)) => quote_ts_string(s),
            None => default_value_for_field_type(ft).to_string(),
        }
    }
}

pub(super) fn int_context(ft: &FieldType) -> BaseType {
    match ft {
        FieldType::Base(ty) => *ty,
        _ => BaseType::Int,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_limits_require_a_matching_descriptor() {
        let mut imports = ImportCollector::default();
        assert_eq!(imports.int_literal(127, BaseType::Int), "127");
        assert_eq!(imports.int_mask(65535), "0xffff");
        assert_eq!(imports.int_literal(0, BaseType::Boolean), "false");
        assert!(imports.ext_values.is_empty());
        assert_eq!(imports.int_literal(127, BaseType::Byte), "Byte.MAX_VALUE");
        assert_eq!(
            imports.int_literal(0, BaseType::Char),
            "Character.MIN_VALUE"
        );
        assert_eq!(imports.int_mask(i32::MIN), "Integer.MIN_VALUE");
        assert_eq!(imports.long_mask(i64::MAX), "Long.MAX_VALUE");
    }

    #[test]
    fn floating_limits_keep_their_precision_and_signed_zero() {
        let mut imports = ImportCollector::default();
        assert_eq!(imports.float_literal(-0.0), "-0");
        assert_eq!(imports.double_literal(0.0), "0");
        assert_eq!(imports.float_literal(f32::from_bits(1)), "Float.MIN_VALUE");
        assert_eq!(
            imports.double_literal(f64::from_bits(1)),
            "Double.MIN_VALUE"
        );
        assert_eq!(
            imports.double_literal(f64::from(f32::MIN_POSITIVE)),
            "Float.MIN_NORMAL"
        );
        assert_eq!(imports.double_literal(-f64::MAX), "-Double.MAX_VALUE");
        assert_eq!(
            imports.double_literal(f64::from(i32::MAX)),
            "Integer.MAX_VALUE"
        );
        assert_eq!(imports.float_literal(i32::MAX as f32), "2147483648");
    }

    #[test]
    fn widened_integer_limits_share_one_bigint_without_shadowing_a_binding() {
        let mut imports = ImportCollector::default();
        imports
            .occupied_names
            .insert("integerMaxValueAsLong".into());
        let name = imports.long_literal(i64::from(i32::MAX));
        assert_eq!(name, "integerMaxValueAsLong$");
        assert_eq!(imports.long_mask(i64::from(i32::MAX)), name);
        assert_eq!(imports.module_decls.len(), 1);
        assert_eq!(imports.module_decls[&name], "BigInt(Integer.MAX_VALUE)");
    }
}
