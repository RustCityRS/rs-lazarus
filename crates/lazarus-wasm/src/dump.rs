//! The JSON that lazarus-ts writes when `LAZARUS_WASM_DUMP` is set (`crates/lazarus-ts/src/wasm_dump.rs`).

use lazarus_cfg::StructuredStmt;
use lazarus_classfile::{ConstantValue, MemberRef};
use lazarus_ir::{InvokeKind, IrExpr, IrParam, IrStmt, IrType, LocalVar, StackReg};
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Dump {
    pub classes: Vec<Class>,
    /// `(owner, name, descriptor, value)`: initializers lazarus moved onto field declarations.
    #[serde(default)]
    pub field_inits: Vec<(String, String, String, IrExpr)>,
    /// Runtime members the TypeScript front end found (`std/tools/wasm/frontend.ts`): each is
    /// an import named by its key.
    #[serde(default)]
    pub externals: Vec<External>,
    /// `class.method(descriptor)` of methods the glue calls.
    #[serde(default)]
    pub exports: Vec<String>,
}

#[derive(Deserialize, Clone)]
pub struct External {
    pub key: String,
    pub kind: String,
    pub params: Vec<String>,
    pub ret: String,
    /// The client awaits it: a suspending import.
    #[serde(rename = "await", default)]
    pub awaits: bool,
}

impl Dump {
    /// Puts the initializers lazarus hoisted onto field declarations back where Java runs them:
    /// static ones at the start of `<clinit>`, instance ones right after each constructor's
    /// `super(...)` call (not in constructors that delegate with `this(...)`).
    pub fn reinsert_field_inits(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        let mut statics: Vec<(usize, StructuredStmt)> = Vec::new();
        for (owner, name, desc, value) in std::mem::take(&mut self.field_inits) {
            let Some(ci) = self.classes.iter().position(|c| c.name == owner) else {
                warnings.push(format!("initializer of {owner}.{name}: no such class"));
                continue;
            };
            let is_static = self.classes[ci]
                .fields
                .iter()
                .find(|f| f.name == name && f.descriptor == desc)
                .is_none_or(Field::is_static);
            let field = MemberRef {
                owner: owner.clone(),
                name,
                descriptor: desc,
                is_interface: false,
            };
            if is_static {
                statics.push((ci, StructuredStmt::Ir(IrStmt::PutStatic { field, value })));
                continue;
            }
            for m in self.classes[ci]
                .methods
                .iter_mut()
                .filter(|m| m.name == "<init>")
            {
                let Some(body) = m.body.as_mut() else {
                    continue;
                };
                let super_call = body.iter().position(|s| {
                    matches!(s, StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke {
                        kind: InvokeKind::Special,
                        method,
                        receiver: Some(r),
                        ..
                    })) if method.name == "<init>" && matches!(**r, IrExpr::This(_)))
                });
                let at = match super_call {
                    Some(i) => {
                        let StructuredStmt::Ir(IrStmt::Expr(IrExpr::Invoke { method, .. })) =
                            &body[i]
                        else {
                            unreachable!()
                        };
                        if method.owner == owner {
                            continue; // this(...): the delegated constructor initializes
                        }
                        i + 1
                    }
                    None => 0,
                };
                body.insert(
                    at,
                    StructuredStmt::Ir(IrStmt::PutField {
                        field: field.clone(),
                        receiver: IrExpr::This(owner.clone()),
                        value: value.clone(),
                    }),
                );
            }
        }
        // static initializers go first, in the order given
        let mut by_class: std::collections::BTreeMap<usize, Vec<StructuredStmt>> =
            Default::default();
        for (ci, s) in statics {
            by_class.entry(ci).or_default().push(s);
        }
        for (ci, stmts) in by_class {
            let cls = &mut self.classes[ci];
            match cls.methods.iter_mut().find(|m| m.name == "<clinit>") {
                Some(m) => {
                    let body = m.body.get_or_insert_with(Vec::new);
                    body.splice(0..0, stmts);
                }
                None => cls.methods.push(Method {
                    name: "<clinit>".to_owned(),
                    descriptor: "()V".to_owned(),
                    access: ACC_STATIC,
                    mapped: None,
                    params: Vec::new(),
                    locals: Vec::new(),
                    stack_regs: Vec::new(),
                    body: Some(stmts),
                    optimized: false,
                }),
            }
        }
        warnings
    }
}

#[derive(Deserialize)]
pub struct Class {
    pub name: String,
    pub mapped: Option<String>,
    #[serde(rename = "super")]
    pub super_class: Option<String>,
    pub interfaces: Vec<String>,
    pub access: u16,
    pub fields: Vec<Field>,
    pub methods: Vec<Method>,
}

#[derive(Deserialize)]
pub struct Field {
    pub name: String,
    pub descriptor: String,
    pub access: u16,
    pub constant: Option<ConstantValue>,
    #[allow(dead_code)]
    pub mapped: Option<String>,
}

#[derive(Deserialize)]
pub struct Method {
    pub name: String,
    pub descriptor: String,
    pub access: u16,
    pub mapped: Option<String>,
    pub params: Vec<IrParam>,
    pub locals: Vec<(LocalVar, IrType)>,
    pub stack_regs: Vec<(StackReg, IrType)>,
    pub body: Option<Vec<StructuredStmt>>,
    #[allow(dead_code)]
    pub optimized: bool,
}

pub const ACC_PRIVATE: u16 = 0x0002;
pub const ACC_STATIC: u16 = 0x0008;
pub const ACC_INTERFACE: u16 = 0x0200;
pub const ACC_ABSTRACT: u16 = 0x0400;

impl Method {
    pub fn is_static(&self) -> bool {
        self.access & ACC_STATIC != 0
    }
    /// Can be overridden: an instance method that is not private and not a constructor.
    pub fn is_virtual(&self) -> bool {
        self.access & (ACC_STATIC | ACC_PRIVATE) == 0
            && self.name != "<init>"
            && self.name != "<clinit>"
    }
}

impl Field {
    pub fn is_static(&self) -> bool {
        self.access & ACC_STATIC != 0
    }
}

impl Class {
    pub fn is_interface(&self) -> bool {
        self.access & ACC_INTERFACE != 0
    }
    pub fn is_abstract(&self) -> bool {
        self.access & (ACC_ABSTRACT | ACC_INTERFACE) != 0
    }
}
