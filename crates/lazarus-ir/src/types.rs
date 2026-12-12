use std::collections::{BTreeMap, BTreeSet};

use lazarus_classfile::{
    AccessFlags, BaseType, ClassFile, FieldType, MemberRef, NewArrayType, ReturnType,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IrError {
    #[error("bytecode lift error in {class}.{method}{desc}: {message}")]
    LiftError {
        class: String,
        method: String,
        desc: String,
        message: String,
    },

    #[error("classfile error: {0}")]
    ClassFile(#[from] lazarus_classfile::ClassFileError),
}

pub type Result<T> = std::result::Result<T, IrError>;

/// Element type of a JVM array (preserving sub-int element kinds for monomorphic TS arrays).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ArrayElemType {
    Boolean,
    Byte,
    Short,
    Char,
    Int,
    Long,
    Float,
    Double,
    Ref(String),
    Array(Box<ArrayElemType>),
}

impl ArrayElemType {
    pub fn from_field_type(ft: &FieldType) -> Self {
        match ft {
            FieldType::Base(BaseType::Boolean) => Self::Boolean,
            FieldType::Base(BaseType::Byte) => Self::Byte,
            FieldType::Base(BaseType::Short) => Self::Short,
            FieldType::Base(BaseType::Char) => Self::Char,
            FieldType::Base(BaseType::Int) => Self::Int,
            FieldType::Base(BaseType::Long) => Self::Long,
            FieldType::Base(BaseType::Float) => Self::Float,
            FieldType::Base(BaseType::Double) => Self::Double,
            FieldType::Object(cls) => Self::Ref(cls.clone()),
            FieldType::Array(inner) => Self::Array(Box::new(Self::from_field_type(inner))),
        }
    }

    pub fn from_newarray(ty: NewArrayType) -> Self {
        match ty {
            NewArrayType::Boolean => Self::Boolean,
            NewArrayType::Char => Self::Char,
            NewArrayType::Float => Self::Float,
            NewArrayType::Double => Self::Double,
            NewArrayType::Byte => Self::Byte,
            NewArrayType::Short => Self::Short,
            NewArrayType::Int => Self::Int,
            NewArrayType::Long => Self::Long,
        }
    }

    pub fn to_ir_type(&self) -> IrType {
        match self {
            Self::Boolean | Self::Byte | Self::Short | Self::Char | Self::Int => IrType::Int,
            Self::Long => IrType::Long,
            Self::Float => IrType::Float,
            Self::Double => IrType::Double,
            Self::Ref(cls) => IrType::Ref(cls.clone()),
            Self::Array(inner) => IrType::Array(inner.clone()),
        }
    }
}

/// JVM computational / IR value type.
///
/// Sub-int primitives (`boolean`, `byte`, `short`, `char`) widen to `Int` on the JVM stack,
/// matching the JVM spec, while fields/params/arrays preserve exact narrow types.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum IrType {
    Int,
    Long,
    Float,
    Double,
    Ref(String),
    Array(Box<ArrayElemType>),
    /// Uninitialized instance created by `new <class>` before `<init>`.
    Uninitialized {
        class: String,
        alloc_pc: u32,
    },
    Null,
    Void,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum TypeBucket {
    Int,
    Long,
    Float,
    Double,
    Ref,
}

impl IrType {
    pub fn from_field_type(ft: &FieldType) -> Self {
        match ft {
            FieldType::Base(
                BaseType::Boolean
                | BaseType::Byte
                | BaseType::Short
                | BaseType::Char
                | BaseType::Int,
            ) => Self::Int,
            FieldType::Base(BaseType::Long) => Self::Long,
            FieldType::Base(BaseType::Float) => Self::Float,
            FieldType::Base(BaseType::Double) => Self::Double,
            FieldType::Object(cls) => Self::Ref(cls.clone()),
            FieldType::Array(inner) => Self::Array(Box::new(ArrayElemType::from_field_type(inner))),
        }
    }

    pub fn from_return_type(rt: &ReturnType) -> Self {
        match rt {
            ReturnType::Void => Self::Void,
            ReturnType::Type(ft) => Self::from_field_type(ft),
        }
    }

    pub fn is_category2(&self) -> bool {
        matches!(self, IrType::Long | IrType::Double)
    }

    pub fn is_ref(&self) -> bool {
        matches!(
            self,
            IrType::Ref(_) | IrType::Array(_) | IrType::Null | IrType::Uninitialized { .. }
        )
    }

    pub fn bucket(&self) -> TypeBucket {
        match self {
            IrType::Int => TypeBucket::Int,
            IrType::Long => TypeBucket::Long,
            IrType::Float => TypeBucket::Float,
            IrType::Double => TypeBucket::Double,
            IrType::Ref(_)
            | IrType::Array(_)
            | IrType::Null
            | IrType::Uninitialized { .. }
            | IrType::Void => TypeBucket::Ref,
        }
    }

    /// Join two types at a CFG merge point using the class hierarchy for LCA.
    pub fn join(a: &IrType, b: &IrType, hierarchy: &ClassHierarchy) -> IrType {
        if a == b {
            return a.clone();
        }
        match (a, b) {
            (IrType::Null, other) if other.is_ref() => other.clone(),
            (other, IrType::Null) if other.is_ref() => other.clone(),
            (IrType::Ref(ca), IrType::Ref(cb)) => IrType::Ref(hierarchy.lca(ca, cb)),
            (IrType::Array(ea), IrType::Array(eb)) => {
                if ea == eb {
                    IrType::Array(ea.clone())
                } else {
                    IrType::Ref("java/lang/Object".to_string())
                }
            }
            (IrType::Uninitialized { class, .. }, IrType::Ref(cb))
            | (IrType::Ref(cb), IrType::Uninitialized { class, .. }) => {
                IrType::Ref(hierarchy.lca(class, cb))
            }
            (x, y) if x.is_ref() && y.is_ref() => IrType::Ref("java/lang/Object".to_string()),
            _ => a.clone(),
        }
    }
}

/// The superclass, direct superinterfaces and field declarations from a JVM class file.
#[derive(Debug, Clone, Default)]
struct HierarchyClass {
    superclass: Option<String>,
    interfaces: Vec<String>,
    fields: BTreeMap<String, Vec<(String, AccessFlags)>>,
}

/// Class hierarchy used for type joins and field resolution during IR lifting.
#[derive(Debug, Clone, Default)]
pub struct ClassHierarchy {
    classes: BTreeMap<String, HierarchyClass>,
}

impl ClassHierarchy {
    pub fn from_classes(classes: &[ClassFile]) -> Self {
        let mut hierarchy = Self::default();
        for cf in classes {
            let class = hierarchy.classes.entry(cf.this_class.clone()).or_default();
            class.superclass = cf.super_class.clone();
            class.interfaces = cf.interfaces.clone();
            for field in &cf.fields {
                class
                    .fields
                    .entry(field.name.clone())
                    .or_default()
                    .push((field.descriptor.clone(), field.access_flags));
            }
        }
        // Seed common JDK hierarchy edges so LCA between JDK classes is accurate
        let jdk_edges = [
            ("java/applet/Applet", "java/awt/Panel"),
            ("java/awt/Panel", "java/awt/Container"),
            ("java/awt/Frame", "java/awt/Window"),
            ("java/awt/Window", "java/awt/Container"),
            ("java/awt/Canvas", "java/awt/Component"),
            ("java/awt/Graphics2D", "java/awt/Graphics"),
            ("java/awt/Container", "java/awt/Component"),
            ("java/awt/Component", "java/lang/Object"),
            ("java/awt/event/KeyEvent", "java/awt/event/InputEvent"),
            ("java/awt/event/MouseEvent", "java/awt/event/InputEvent"),
            (
                "java/awt/event/MouseWheelEvent",
                "java/awt/event/MouseEvent",
            ),
            ("java/awt/event/InputEvent", "java/awt/event/ComponentEvent"),
            ("java/awt/event/FocusEvent", "java/awt/event/ComponentEvent"),
            (
                "java/awt/event/WindowEvent",
                "java/awt/event/ComponentEvent",
            ),
            ("java/awt/event/ComponentEvent", "java/awt/AWTEvent"),
            ("java/awt/AWTEvent", "java/util/EventObject"),
            (
                "java/awt/image/DirectColorModel",
                "java/awt/image/ColorModel",
            ),
            ("java/awt/image/BufferedImage", "java/awt/Image"),
            ("java/io/DataInputStream", "java/io/FilterInputStream"),
            ("java/io/BufferedInputStream", "java/io/FilterInputStream"),
            ("java/io/FilterInputStream", "java/io/InputStream"),
            ("java/io/FileInputStream", "java/io/InputStream"),
            ("java/io/ByteArrayInputStream", "java/io/InputStream"),
            ("java/util/zip/GZIPInputStream", "java/io/FilterInputStream"),
            ("java/io/DataOutputStream", "java/io/FilterOutputStream"),
            ("java/io/FilterOutputStream", "java/io/OutputStream"),
            ("java/io/FileOutputStream", "java/io/OutputStream"),
            ("java/io/ByteArrayOutputStream", "java/io/OutputStream"),
            ("java/io/PrintStream", "java/io/FilterOutputStream"),
            ("java/io/EOFException", "java/io/IOException"),
            ("java/io/FileNotFoundException", "java/io/IOException"),
            ("java/io/IOException", "java/lang/Exception"),
            ("java/lang/InterruptedException", "java/lang/Exception"),
            (
                "java/lang/IllegalThreadStateException",
                "java/lang/IllegalArgumentException",
            ),
            (
                "java/lang/NegativeArraySizeException",
                "java/lang/RuntimeException",
            ),
            (
                "java/lang/NullPointerException",
                "java/lang/RuntimeException",
            ),
            (
                "java/lang/ArrayIndexOutOfBoundsException",
                "java/lang/RuntimeException",
            ),
            (
                "java/lang/IllegalArgumentException",
                "java/lang/RuntimeException",
            ),
            (
                "java/lang/IllegalStateException",
                "java/lang/RuntimeException",
            ),
            ("java/lang/RuntimeException", "java/lang/Exception"),
            ("java/lang/Exception", "java/lang/Throwable"),
            ("java/lang/Error", "java/lang/Throwable"),
            ("java/lang/LinkageError", "java/lang/Error"),
            (
                "java/lang/ExceptionInInitializerError",
                "java/lang/LinkageError",
            ),
            ("java/lang/NoClassDefFoundError", "java/lang/LinkageError"),
            ("java/lang/Throwable", "java/lang/Object"),
            ("java/util/GregorianCalendar", "java/util/Calendar"),
            ("java/util/zip/GZIPInputStream", "java/io/InputStream"),
            ("java/util/zip/DataFormatException", "java/lang/Exception"),
            (
                "javax/sound/midi/InvalidMidiDataException",
                "java/lang/Exception",
            ),
            (
                "javax/sound/midi/ShortMessage",
                "javax/sound/midi/MidiMessage",
            ),
            (
                "java/security/InvalidParameterException",
                "java/lang/IllegalArgumentException",
            ),
            ("java/nio/CharBuffer", "java/nio/Buffer"),
            ("java/nio/DoubleBuffer", "java/nio/Buffer"),
            ("java/nio/LongBuffer", "java/nio/Buffer"),
            ("javax/sound/sampled/DataLine", "javax/sound/sampled/Line"),
            (
                "javax/sound/sampled/SourceDataLine",
                "javax/sound/sampled/DataLine",
            ),
        ];
        for (sub, sup) in jdk_edges {
            hierarchy
                .classes
                .entry(sub.to_string())
                .or_insert_with(|| HierarchyClass {
                    superclass: Some(sup.to_string()),
                    ..Default::default()
                });
        }
        hierarchy
    }

    pub fn lca(&self, a: &str, b: &str) -> String {
        if a == b {
            return a.to_string();
        }
        let mut ancestors_a = BTreeSet::new();
        let mut cur = Some(a.to_string());
        while let Some(c) = cur {
            if !ancestors_a.insert(c.clone()) {
                break;
            }
            cur = self.superclass(&c).map(str::to_owned);
        }

        let mut cur = Some(b.to_string());
        let mut seen = BTreeSet::new();
        while let Some(c) = cur {
            if ancestors_a.contains(&c) {
                return c;
            }
            if !seen.insert(c.clone()) {
                break;
            }
            cur = self.superclass(&c).map(str::to_owned);
        }

        "java/lang/Object".to_string()
    }

    pub fn superclass(&self, cls: &str) -> Option<&str> {
        self.classes.get(cls)?.superclass.as_deref()
    }

    pub fn insert_superclass(&mut self, cls: impl Into<String>, sup: impl Into<String>) {
        self.classes.entry(cls.into()).or_default().superclass = Some(sup.into());
    }

    /// JVMS §5.4.3.2. Both getstatic and putstatic access the declaring class's single field,
    /// even when the constant pool names a subclass. Keep external references as supplied.
    pub(crate) fn resolve_static_field(&self, mut field: MemberRef) -> MemberRef {
        let owner = self.field_owner(&field);
        if owner != field.owner {
            field.owner = owner.to_owned();
        }
        field
    }

    pub(crate) fn field_owner<'a>(&'a self, field: &'a MemberRef) -> &'a str {
        self.declaring_field_owner(field).unwrap_or(&field.owner)
    }

    /// The class that actually declares a field, including inherited references.
    pub fn declaring_field_owner(&self, field: &MemberRef) -> Option<&str> {
        self.declaring_field(&field.owner, field, &mut BTreeSet::new())
            .map(|(owner, _)| owner)
    }

    /// A read of a volatile or unresolved field must be preserved when its result is unused.
    pub fn is_nonvolatile_field(&self, field: &MemberRef) -> bool {
        self.declaring_field(&field.owner, field, &mut BTreeSet::new())
            .is_some_and(|(_, flags)| !flags.has(AccessFlags::VOLATILE_OR_BRIDGE))
    }

    /// JVMS §5.4.3.2 lookup order is the named class, its superinterfaces, then its superclass.
    fn declaring_field<'a>(
        &'a self,
        owner: &str,
        field: &MemberRef,
        seen: &mut BTreeSet<&'a str>,
    ) -> Option<(&'a str, AccessFlags)> {
        let (owner, class) = self.classes.get_key_value(owner)?;
        if let Some((_, flags)) = class
            .fields
            .get(&field.name)
            .and_then(|decls| decls.iter().find(|(desc, _)| desc == &field.descriptor))
        {
            return Some((owner, *flags));
        }
        if !seen.insert(owner) {
            return None;
        }
        class
            .interfaces
            .iter()
            .chain(&class.superclass)
            .find_map(|parent| self.declaring_field(parent, field, seen))
    }

    /// Returns true if `sub` is equal to `sup` or transitively extends `sup`
    /// (covering both internal classes and seeded JDK superclass chains).
    pub fn is_subclass(&self, sub: &str, sup: &str) -> bool {
        if sub == sup || sup == "java/lang/Object" {
            return true;
        }
        let mut cur = Some(sub.to_string());
        let mut seen = BTreeSet::new();
        while let Some(c) = cur {
            if c == sup {
                return true;
            }
            if !seen.insert(c.clone()) {
                break;
            }
            cur = self.superclass(&c).map(str::to_owned);
        }
        false
    }
}

/// Identifies a local variable split by `(jvm_slot, type_bucket)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct LocalVar {
    pub slot: u16,
    pub bucket: TypeBucket,
}

/// Identifies a cross-block operand stack register split by `(stack_depth, type_bucket)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct StackReg {
    pub slot: u16,
    pub bucket: TypeBucket,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BinOp {
    IAdd,
    ISub,
    IMul,
    IDiv,
    IRem,
    IShl,
    IShr,
    IUShr,
    IAnd,
    IOr,
    IXor,

    LAdd,
    LSub,
    LMul,
    LDiv,
    LRem,
    LShl,
    LShr,
    LUShr,
    LAnd,
    LOr,
    LXor,

    FAdd,
    FSub,
    FMul,
    FDiv,
    FRem,

    DAdd,
    DSub,
    DMul,
    DDiv,
    DRem,

    LCmp,
    FCmpL,
    FCmpG,
    DCmpL,
    DCmpG,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum UnOp {
    INeg,
    LNeg,
    FNeg,
    DNeg,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Ge,
    Gt,
    Le,
}

impl CmpOp {
    pub fn invert(self) -> Self {
        match self {
            CmpOp::Eq => CmpOp::Ne,
            CmpOp::Ne => CmpOp::Eq,
            CmpOp::Lt => CmpOp::Ge,
            CmpOp::Ge => CmpOp::Lt,
            CmpOp::Gt => CmpOp::Le,
            CmpOp::Le => CmpOp::Gt,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InvokeKind {
    Virtual,
    Special,
    Static,
    Interface,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum IrExpr {
    Null,
    IntConst(i32),
    LongConst(i64),
    FloatConst(f32),
    DoubleConst(f64),
    StringConst(String),
    ClassConst(String),
    This(String),
    Local(LocalVar, IrType),
    Temp(u32, IrType),
    StackReg(StackReg, IrType),

    BinOp {
        op: BinOp,
        lhs: Box<IrExpr>,
        rhs: Box<IrExpr>,
        ty: IrType,
    },
    UnOp {
        op: UnOp,
        operand: Box<IrExpr>,
        ty: IrType,
    },
    ArrayLoad {
        elem: ArrayElemType,
        array: Box<IrExpr>,
        index: Box<IrExpr>,
    },
    ArrayLength(Box<IrExpr>),
    GetStatic {
        field: MemberRef,
        ty: IrType,
    },
    GetField {
        field: MemberRef,
        receiver: Box<IrExpr>,
        ty: IrType,
    },
    Invoke {
        kind: InvokeKind,
        method: MemberRef,
        receiver: Option<Box<IrExpr>>,
        args: Vec<IrExpr>,
        ret_ty: IrType,
    },
    /// Allocate an uninitialized instance of an internal class (paired with `$init_N`).
    Alloc(String),
    /// Constructed external/JDK object (`new Foo(args...)`, or `JString.from...`).
    NewExternal {
        class: String,
        ctor_desc: String,
        args: Vec<IrExpr>,
    },
    /// Combined internal `new Foo(args...)` allocation + `<init>` constructor call.
    NewObject {
        class: String,
        ctor_desc: String,
        args: Vec<IrExpr>,
    },
    NewArray {
        elem: ArrayElemType,
        length: Box<IrExpr>,
    },
    /// Collapsed array literal (`new Int32Array([a, b, c])` or `[a, b, c]`).
    ArrayInit {
        elem: ArrayElemType,
        elements: Vec<IrExpr>,
    },
    MultiANewArray {
        elem: ArrayElemType,
        dims: Vec<IrExpr>,
    },
    CheckCast {
        expr: Box<IrExpr>,
        target: IrType,
    },
    InstanceOf {
        expr: Box<IrExpr>,
        target: IrType,
    },
    /// Collapsed `StringBuffer`/`StringBuilder` concatenation chain (`a + b + c`).
    StringConcat(Vec<IrExpr>),
    /// Post-increment / post-decrement on an `int` instance field (`recv.field++` or `recv.field--`).
    PostIncField {
        receiver: Box<IrExpr>,
        field: MemberRef,
        delta: i32,
    },
    /// Post-increment / post-decrement on an `int` static field (`Owner.field++` or `Owner.field--`).
    PostIncStatic {
        field: MemberRef,
        delta: i32,
    },
    /// Post-increment / post-decrement on an `int` local variable (`var1++` or `var1--`).
    PostIncLocal {
        var: LocalVar,
        delta: i32,
    },
    /// Conditional expression (`cond ? then_expr : else_expr`) recovered from diamond CFGs.
    Ternary {
        cond: Box<IrCondition>,
        then_expr: Box<IrExpr>,
        else_expr: Box<IrExpr>,
        ty: IrType,
    },
}

impl IrExpr {
    pub fn ty(&self) -> IrType {
        match self {
            IrExpr::Null => IrType::Null,
            IrExpr::IntConst(_) => IrType::Int,
            IrExpr::LongConst(_) => IrType::Long,
            IrExpr::FloatConst(_) => IrType::Float,
            IrExpr::DoubleConst(_) => IrType::Double,
            IrExpr::StringConst(_) => IrType::Ref("java/lang/String".to_string()),
            IrExpr::ClassConst(_) => IrType::Ref("java/lang/Class".to_string()),
            IrExpr::This(cls) => IrType::Ref(cls.clone()),
            IrExpr::Local(_, t) | IrExpr::Temp(_, t) | IrExpr::StackReg(_, t) => t.clone(),
            IrExpr::BinOp { ty, .. } | IrExpr::UnOp { ty, .. } => ty.clone(),
            IrExpr::ArrayLoad { elem, .. } => elem.to_ir_type(),
            IrExpr::ArrayLength(_) => IrType::Int,
            IrExpr::GetStatic { ty, .. } | IrExpr::GetField { ty, .. } => ty.clone(),
            IrExpr::Invoke { ret_ty, .. } => ret_ty.clone(),
            IrExpr::Alloc(cls)
            | IrExpr::NewExternal { class: cls, .. }
            | IrExpr::NewObject { class: cls, .. } => IrType::Ref(cls.clone()),
            IrExpr::NewArray { elem, .. }
            | IrExpr::ArrayInit { elem, .. }
            | IrExpr::MultiANewArray { elem, .. } => IrType::Array(Box::new(elem.clone())),
            IrExpr::CheckCast { target, .. } => target.clone(),
            IrExpr::InstanceOf { .. }
            | IrExpr::PostIncField { .. }
            | IrExpr::PostIncStatic { .. }
            | IrExpr::PostIncLocal { .. } => IrType::Int,
            IrExpr::StringConcat(_) => IrType::Ref("java/lang/String".to_string()),
            IrExpr::Ternary { ty, .. } => ty.clone(),
        }
    }

    pub fn is_pure_atom(&self) -> bool {
        matches!(
            self,
            IrExpr::Null
                | IrExpr::IntConst(_)
                | IrExpr::LongConst(_)
                | IrExpr::FloatConst(_)
                | IrExpr::DoubleConst(_)
                | IrExpr::StringConst(_)
                | IrExpr::ClassConst(_)
                | IrExpr::This(_)
                | IrExpr::Temp(_, _)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum IrStmt {
    AssignLocal {
        dst: LocalVar,
        value: IrExpr,
    },
    AssignTemp {
        id: u32,
        ty: IrType,
        value: IrExpr,
    },
    AssignStackReg {
        reg: StackReg,
        ty: IrType,
        value: IrExpr,
    },
    ArrayStore {
        elem: ArrayElemType,
        array: IrExpr,
        index: IrExpr,
        value: IrExpr,
    },
    PutStatic {
        field: MemberRef,
        value: IrExpr,
    },
    PutField {
        field: MemberRef,
        receiver: IrExpr,
        value: IrExpr,
    },
    Expr(IrExpr),
    MonitorEnter(IrExpr),
    MonitorExit(IrExpr),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum IrCondition {
    IntCmp { op: CmpOp, lhs: IrExpr, rhs: IrExpr },
    RefCmp { eq: bool, lhs: IrExpr, rhs: IrExpr },
    IsNull { is_null: bool, expr: IrExpr },
    And(Box<IrCondition>, Box<IrCondition>),
    Or(Box<IrCondition>, Box<IrCondition>),
}

impl IrCondition {
    pub(crate) fn constant(value: bool) -> Self {
        Self::IntCmp {
            op: if value { CmpOp::Ne } else { CmpOp::Eq },
            lhs: IrExpr::IntConst(1),
            rhs: IrExpr::IntConst(0),
        }
    }

    /// Moves this condition out, leaving a constant false condition in its place.
    pub fn take(&mut self) -> Self {
        std::mem::replace(self, Self::constant(false))
    }

    pub fn invert(self) -> Self {
        match self {
            IrCondition::IntCmp { op, lhs, rhs } => IrCondition::IntCmp {
                op: op.invert(),
                lhs,
                rhs,
            },
            IrCondition::RefCmp { eq, lhs, rhs } => IrCondition::RefCmp { eq: !eq, lhs, rhs },
            IrCondition::IsNull { is_null, expr } => IrCondition::IsNull {
                is_null: !is_null,
                expr,
            },
            IrCondition::And(a, b) => IrCondition::Or(Box::new(a.invert()), Box::new(b.invert())),
            IrCondition::Or(a, b) => IrCondition::And(Box::new(a.invert()), Box::new(b.invert())),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum IrTerminator {
    Goto(u32),
    CondBranch {
        cond: IrCondition,
        true_target: u32,
        false_target: u32,
    },
    Switch {
        expr: IrExpr,
        cases: Vec<(i32, u32)>,
        default_target: u32,
    },
    Return(Option<IrExpr>),
    Throw(IrExpr),
    Unreachable,
}

impl IrTerminator {
    pub fn successors(&self) -> Vec<u32> {
        match self {
            IrTerminator::Goto(t) => vec![*t],
            IrTerminator::CondBranch {
                true_target,
                false_target,
                ..
            } => vec![*true_target, *false_target],
            IrTerminator::Switch {
                cases,
                default_target,
                ..
            } => {
                let mut out = Vec::with_capacity(cases.len() + 1);
                for (_, t) in cases {
                    if !out.contains(t) {
                        out.push(*t);
                    }
                }
                if !out.contains(default_target) {
                    out.push(*default_target);
                }
                out
            }
            IrTerminator::Return(_) | IrTerminator::Throw(_) | IrTerminator::Unreachable => {
                Vec::new()
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockExceptionEdge {
    pub catch_type: Option<String>,
    pub handler_block: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IrBlock {
    pub id: u32,
    pub start_pc: u32,
    pub stmts: Vec<IrStmt>,
    pub terminator: IrTerminator,
    pub exception_edges: Vec<BlockExceptionEdge>,
    pub is_handler_entry: bool,
    pub handler_catch_type: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IrParam {
    pub slot: u16,
    pub field_type: FieldType,
    pub ir_type: IrType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IrMethod {
    pub class_name: String,
    pub method_name: String,
    pub descriptor: String,
    pub is_static: bool,
    pub params: Vec<IrParam>,
    pub return_type: ReturnType,
    pub blocks: Vec<IrBlock>,
    /// Declared local variables (excluding `this` and parameter slots in their parameter bucket).
    pub locals: BTreeMap<LocalVar, IrType>,
    /// Cross-block stack registers needed (`$s0_i`, `$s0_r`, ...).
    pub stack_regs: BTreeMap<StackReg, IrType>,
    /// Mapped variable name per local slot, when the method was lifted with [`crate::LocalNames`].
    pub slot_names: BTreeMap<u16, String>,
    /// Slots created by IR passes, mapped to the slot whose variable they were split from.
    pub slot_origins: BTreeMap<u16, u16>,
}
