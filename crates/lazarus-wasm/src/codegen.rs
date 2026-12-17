//! Structured IR to WasmGC instructions.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use lazarus_cfg::{FINALLY_CATCH, StructuredCatch, StructuredStmt};
use lazarus_classfile::{
    BaseType, ConstantValue, FieldType as JFieldType, MemberRef, ReturnType,
    parse_method_descriptor,
};
use lazarus_ir::{
    ArrayElemType, BinOp, CmpOp, InvokeKind, IrCondition, IrExpr, IrStmt, IrType, LocalVar,
    StackReg, TypeBucket, UnOp,
};
use wasm_encoder::{
    AbstractHeapType, BlockType, Catch, ConstExpr, Function, HeapType, Instruction as I, MemArg,
    MemArgTarget, RefType, ValType,
};

use crate::dump::{External, Method};
use crate::prog::{MKey, Node, Prog, Reach, key, walk};
use crate::types::{
    ARR_KINDS, ArrKind, Types, abs_heap, anyref, arr_kind, nullref, ref_nn, ref_null,
};

pub struct Options {
    /// Null, bounds and divide-by-zero checks that throw catchable Java exceptions. Without
    /// them, those faults trap (cheapest, but a `catch` cannot see them).
    pub explicit_checks: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ty {
    Val(ValType),
    Void,
    /// After `unreachable`, `throw`, `br` or `return`: the stack is polymorphic.
    Never,
}

// Function and global indices are handed out before the number of imports is known, tagged
// with their space; `Gen::remap_*` turns them into real indices once everything is compiled.
pub const F_IMPORT: u32 = 0x4000_0000;
pub const F_METHOD: u32 = 0x8000_0000;
pub const F_HELPER: u32 = 0xC000_0000;
pub const G_IMPORT: u32 = 0x4000_0000;
pub const G_DEFINED: u32 = 0x8000_0000;
/// The imported `env.fiber` global (mutable f64): the current fiber's id, shared with the
/// runtime's `ObjectOps` (its fiber cell), so `fiber()`, `setFiber` and `useFiber` are
/// global.get / global.set, not calls out.
pub const G_FIBER: u32 = 0xC000_0000;
/// The runtime's ObjectOps.fiber(), which gives a thread its fiber id (the front end's key).
const FIBER_KEY: &str = "static:jvm/object#ObjectOps.fiber()D";

/// The module's linear memory, imported as `env.native`. The glue reserves space there for
/// array transfers alongside the native libraries' buffers.
pub const NATIVE_MEMORY: u32 = 0;
const TAG_MASK: u32 = 0xC000_0000;

/// The exceptions the explicit checks throw, as `glue.throw` numbers them.
const THROW_NPE: i32 = 0;
const THROW_AIOOBE: i32 = 1;
/// A catch-all whose TypeScript catch takes only checked exceptions (front end): no trap reaches it.
const CHECKED_CATCH: &str = "$checked";
const THROW_ARITH: i32 = 2;
const THROW_ASE: i32 = 3;
const THROW_CCE: i32 = 4;
/// System.arraycopy's ArrayIndexOutOfBoundsException (the runtime's class, as its arraycopy throws).
const THROW_COPY_BOUNDS: i32 = 5;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Helper {
    IDiv,
    IRem,
    LDiv,
    LRem,
    LCmp,
    FCmp(bool),
    DCmp(bool),
    Throw(i32),
    ArrGet(ArrKind),
    ArrSet(ArrKind),
    ArrLen,
    ArrayCopy,
    /// An array's clone(): a new array of its kind and length, filled by array.copy.
    ArrayClone,
    New(String),
    Multi(ArrayElemType, u32),
    Init,
    /// Exported for the glue: a value's class id, or -1 when it is not a client object.
    ClassId,
    /// Exported for the glue: array crossings through linear memory.
    ArrNew(ArrKind),
    ArrToMem(ArrKind),
    ArrFromMem(ArrKind),
    /// Exported for the glue: a value's one-based index in ARR_KINDS, or 0 for non-arrays.
    ArrKindOf,
    /// `==` on references that may be JS values: ref.eq for wasm objects, else JS `===`.
    RefEq,
    /// Exported for the glue: an element of a reference array (JNI's object arrays).
    ArrGetAny,
    ArrSetAny,
    /// A try body compiled as its own function (trap mode), exported for its JS trampoline.
    Outlined(u32),
}

pub enum GlobalInit {
    Const(ConstExpr),
    Vtable(String),
}

pub struct ImportFn {
    pub module: String,
    pub name: String,
    pub ty: u32,
    /// A type of its own outside the rec group (an engine builtin such as `wasm:js-string`
    /// checks the import's type exactly): its parameters and results.
    pub standalone: Option<(Vec<ValType>, Vec<ValType>)>,
}

/// A function body before its indices are remapped.
pub struct Body {
    pub locals: Vec<ValType>,
    pub code: Vec<I<'static>>,
}

/// A value type for a warning: i32, anyref, (ref null 12), ...
fn vt_name(v: ValType) -> String {
    match v {
        ValType::I32 => "i32".into(),
        ValType::I64 => "i64".into(),
        ValType::F32 => "f32".into(),
        ValType::F64 => "f64".into(),
        ValType::V128 => "v128".into(),
        ValType::Ref(r) => {
            let h = match r.heap_type {
                HeapType::Abstract { ty, .. } => format!("{ty:?}").to_lowercase(),
                HeapType::Concrete(i) => i.to_string(),
                other => format!("{other:?}"),
            };
            if r.nullable {
                format!("(ref null {h})")
            } else {
                format!("(ref {h})")
            }
        }
    }
}

/// What an expression is, for a warning: the call or field it reads, or its kind.
fn describe(e: &IrExpr) -> String {
    match e {
        IrExpr::Invoke { method, .. } => format!(
            "result of {}.{}{}",
            method.owner, method.name, method.descriptor
        ),
        IrExpr::NewExternal {
            class, ctor_desc, ..
        } => format!("new {class}{ctor_desc}"),
        IrExpr::GetField { field, .. } => format!("field {}.{}", field.owner, field.name),
        IrExpr::GetStatic { field, .. } => format!("static {}.{}", field.owner, field.name),
        IrExpr::ArrayLoad { elem, .. } => format!("{elem:?} array element"),
        IrExpr::Local(..) | IrExpr::Temp(..) | IrExpr::StackReg(..) => {
            format!("local {:?}", e.ty())
        }
        IrExpr::CheckCast { expr, target } => format!("({target:?}) {}", describe(expr)),
        IrExpr::Ternary { ty, .. } => format!("ternary {ty:?}"),
        IrExpr::BinOp { op, ty, .. } => format!("{op:?} {ty:?}"),
        IrExpr::UnOp { op, ty, .. } => format!("{op:?} {ty:?}"),
        IrExpr::IntConst(_)
        | IrExpr::LongConst(_)
        | IrExpr::FloatConst(_)
        | IrExpr::DoubleConst(_) => "constant".into(),
        IrExpr::StringConcat(_) => "string concat".into(),
        other => {
            let d = format!("{other:?}");
            d.split([' ', '(', '{'])
                .next()
                .unwrap_or("expr")
                .to_string()
        }
    }
}

pub fn kind_name(k: ArrKind) -> &'static str {
    match k {
        ArrKind::I8 => "i8",
        ArrKind::U8 => "u8",
        ArrKind::I16 => "i16",
        ArrKind::U16 => "u16",
        ArrKind::I32 => "i32",
        ArrKind::I64 => "i64",
        ArrKind::F32 => "f32",
        ArrKind::F64 => "f64",
        ArrKind::Any => "any",
    }
}

fn array_get(k: ArrKind, at: u32) -> I<'static> {
    match k {
        ArrKind::U8 | ArrKind::U16 => I::ArrayGetU(at),
        ArrKind::I8 | ArrKind::I16 => I::ArrayGetS(at),
        _ => I::ArrayGet(at),
    }
}

pub struct Gen<'p> {
    pub prog: &'p Prog<'p>,
    pub types: Types,
    pub opts: Options,
    pub imports: Vec<ImportFn>,
    import_map: HashMap<(String, String), u32>,
    pub literals: Vec<String>,
    literal_map: HashMap<String, u32>,
    externals: HashMap<String, External>,
    pub methods: Vec<MKey>,
    method_index: HashMap<MKey, u32>,
    pub method_types: Vec<u32>,
    pub method_bodies: Vec<Body>,
    pub helpers: Vec<Helper>,
    helper_index: HashMap<Helper, u32>,
    pub helper_types: Vec<u32>,
    pub helper_bodies: Vec<Body>,
    pub globals: Vec<(ValType, bool, GlobalInit)>,
    static_globals: HashMap<MKey, u32>,
    vtable_globals: HashMap<String, u32>,
    pub jstag_type: u32,
    pub warnings: BTreeMap<String, usize>,
    pub clinit_order: Vec<String>,
    /// Try bodies compiled as functions.
    outlined: Vec<Option<OutlinedFn>>,
    /// `(outlined index, may suspend)` per try trampoline, for the glue.
    pub tries: Vec<(u32, bool, String)>,
    /// Methods that may suspend (reach an awaited runtime call).
    suspending: HashSet<MKey>,
    /// Keys of runtime members the client awaits.
    ext_awaits: HashSet<String>,
}

impl<'p> Gen<'p> {
    pub fn new(
        prog: &'p Prog<'p>,
        reach: &'p Reach,
        opts: Options,
        clinit_order: Vec<String>,
        externals: &[External],
    ) -> Self {
        let mut types = Types::build(prog, reach);
        let jstag_type = types.func(&[ValType::Ref(RefType::EXTERNREF)], &[]);
        let ext_awaits: HashSet<String> = externals
            .iter()
            .filter(|e| e.awaits)
            .map(|e| e.key.clone())
            .collect();
        let suspending = compute_suspending(prog, reach, &ext_awaits);
        let methods: Vec<MKey> = reach.methods.iter().cloned().collect();
        let method_index = methods
            .iter()
            .enumerate()
            .map(|(i, k)| (k.clone(), F_METHOD | i as u32))
            .collect();
        Gen {
            prog,
            types,
            opts,
            imports: Vec::new(),
            import_map: HashMap::new(),
            literals: Vec::new(),
            literal_map: HashMap::new(),
            externals: externals
                .iter()
                .map(|e| (e.key.clone(), e.clone()))
                .collect(),
            methods,
            method_index,
            method_types: Vec::new(),
            method_bodies: Vec::new(),
            helpers: Vec::new(),
            helper_index: HashMap::new(),
            helper_types: Vec::new(),
            helper_bodies: Vec::new(),
            globals: Vec::new(),
            static_globals: HashMap::new(),
            vtable_globals: HashMap::new(),
            jstag_type,
            warnings: BTreeMap::new(),
            clinit_order,
            outlined: Vec::new(),
            tries: Vec::new(),
            suspending,
            ext_awaits,
        }
    }

    /// Whether running these statements may suspend (an awaited runtime call, here or below).
    fn stmts_may_suspend(&self, body: &[StructuredStmt]) -> bool {
        let mut found = false;
        walk(body, &mut |n| {
            if !found {
                found = self.node_may_suspend(&n);
            }
        });
        found
    }

    /// Whether evaluating this expression may suspend.
    pub fn expr_may_suspend(&self, e: &IrExpr) -> bool {
        let mut found = false;
        crate::prog::walk_expr(e, &mut |n| {
            if !found {
                found = self.node_may_suspend(&n);
            }
        });
        found
    }

    fn node_may_suspend(&self, n: &Node) -> bool {
        let mut found = false;
        {
            match n {
                Node::Expr(IrExpr::Invoke { kind, method, .. }) => {
                    if method.owner == "$ext" {
                        return self.ext_awaits.contains(&method.name);
                    }
                    if native_suspends(method) {
                        return true;
                    }
                    if self.prog.class(&method.owner).is_none() {
                        return false;
                    }
                    let targets: Vec<MKey> = match kind {
                        InvokeKind::Static | InvokeKind::Special => self
                            .prog
                            .resolve_method(&method.owner, &method.name, &method.descriptor)
                            .map(|(c, _)| key(c, &method.name, &method.descriptor))
                            .into_iter()
                            .collect(),
                        _ => self.prog.implementations(
                            *kind,
                            &method.owner,
                            &method.name,
                            &method.descriptor,
                        ),
                    };
                    found = targets.iter().any(|t| self.suspending.contains(t));
                }
                Node::Expr(IrExpr::NewObject {
                    class, ctor_desc, ..
                }) => {
                    found = self.suspending.contains(&key(class, "<init>", ctor_desc));
                }
                _ => {}
            }
        }
        found
    }

    pub fn warn(&mut self, w: String) {
        *self.warnings.entry(w).or_default() += 1;
    }

    pub fn func_index(&self, k: &MKey) -> Option<u32> {
        self.method_index.get(k).copied()
    }

    pub fn helper(&mut self, h: Helper) -> u32 {
        if let Some(&i) = self.helper_index.get(&h) {
            return i;
        }
        let i = F_HELPER | self.helpers.len() as u32;
        self.helpers.push(h.clone());
        self.helper_index.insert(h, i);
        i
    }

    /// An imported function, typed by its first use.
    pub fn import_fn(
        &mut self,
        module: &str,
        name: &str,
        params: &[ValType],
        results: &[ValType],
    ) -> u32 {
        let k = (module.to_owned(), name.to_owned());
        if let Some(&i) = self.import_map.get(&k) {
            return i;
        }
        let ty = self.types.func(params, results);
        let i = F_IMPORT | self.imports.len() as u32;
        self.imports.push(ImportFn {
            module: module.to_owned(),
            name: name.to_owned(),
            ty,
            standalone: None,
        });
        self.import_map.insert(k, i);
        i
    }

    /// An import whose type stands on its own (outside the rec group), for engine builtins.
    pub fn import_builtin(
        &mut self,
        module: &str,
        name: &str,
        params: &[ValType],
        results: &[ValType],
    ) -> u32 {
        let i = self.import_fn(module, name, params, results);
        let n = (i & !F_IMPORT) as usize;
        self.imports[n].standalone = Some((params.to_vec(), results.to_vec()));
        i
    }

    /// A string literal: an imported immutable global holding the JS string.
    pub fn literal(&mut self, s: &str) -> u32 {
        if let Some(&g) = self.literal_map.get(s) {
            return g;
        }
        let g = G_IMPORT | self.literals.len() as u32;
        self.literals.push(s.to_owned());
        self.literal_map.insert(s.to_owned(), g);
        g
    }

    pub fn external(&self, key: &str) -> Option<&External> {
        self.externals.get(key)
    }

    pub fn remap_fn(&self, idx: u32) -> u32 {
        let n = idx & !TAG_MASK;
        match idx & TAG_MASK {
            F_IMPORT => n,
            F_METHOD => self.imports.len() as u32 + n,
            F_HELPER => (self.imports.len() + self.methods.len()) as u32 + n,
            _ => idx,
        }
    }

    pub fn remap_global(&self, idx: u32) -> u32 {
        let n = idx & !TAG_MASK;
        match idx & TAG_MASK {
            G_IMPORT => n,
            G_FIBER => self.literals.len() as u32,
            G_DEFINED => self.literals.len() as u32 + 1 + n,
            _ => idx,
        }
    }

    pub fn remap(&self, ins: &I<'static>) -> I<'static> {
        match ins {
            I::Call(f) => I::Call(self.remap_fn(*f)),
            I::ReturnCall(f) => I::ReturnCall(self.remap_fn(*f)),
            I::RefFunc(f) => I::RefFunc(self.remap_fn(*f)),
            I::GlobalGet(g) => I::GlobalGet(self.remap_global(*g)),
            I::GlobalSet(g) => I::GlobalSet(self.remap_global(*g)),
            other => other.clone(),
        }
    }

    pub fn finish(&self, b: &Body) -> Function {
        let mut f = Function::new(compress_locals(&b.locals));
        for ins in &b.code {
            f.instruction(&self.remap(ins));
        }
        f
    }

    pub fn this_class(&self, class: &str, m: &Method) -> &'p str {
        self.prog.this_class(class, m)
    }

    pub fn sig(&self, class: &str, m: &Method) -> (Vec<ValType>, Option<ValType>) {
        let this = (!m.is_static()).then(|| self.this_class(class, m));
        self.types.method_sig(this, &m.descriptor)
    }

    fn static_global(&mut self, field: &MemberRef) -> (u32, ValType) {
        let (k, constant) =
            match self
                .prog
                .resolve_field(&field.owner, &field.name, &field.descriptor)
            {
                Some((dc, f)) => (key(dc, &f.name, &f.descriptor), f.constant.clone()),
                None => (key(&field.owner, &field.name, &field.descriptor), None),
            };
        let vt = self.types.val_of_desc(&field.descriptor);
        if let Some(&g) = self.static_globals.get(&k) {
            return (g, vt);
        }
        let init = match (constant, vt) {
            (Some(ConstantValue::Integer(v)), ValType::I32) => ConstExpr::i32_const(v),
            (Some(ConstantValue::Long(v)), ValType::I64) => ConstExpr::i64_const(v),
            (Some(ConstantValue::Float(v)), ValType::F32) => ConstExpr::f32_const(v.into()),
            (Some(ConstantValue::Double(v)), ValType::F64) => ConstExpr::f64_const(v.into()),
            _ => default_const(vt),
        };
        let g = G_DEFINED | self.globals.len() as u32;
        self.globals.push((vt, true, GlobalInit::Const(init)));
        self.static_globals.insert(k, g);
        (g, vt)
    }

    fn vtable_global(&mut self, class: &str) -> u32 {
        if let Some(&g) = self.vtable_globals.get(class) {
            return g;
        }
        let g = G_DEFINED | self.globals.len() as u32;
        let vt = ref_nn(self.types.vtables[class]);
        self.globals
            .push((vt, false, GlobalInit::Vtable(class.to_owned())));
        self.vtable_globals.insert(class.to_owned(), g);
        g
    }

    /// The constant expression that builds a class's vtable (indices remapped).
    pub fn vtable_init(&self, class: &str) -> ConstExpr {
        let mut insns = vec![I::I32Const(self.types.class_ids[class])];
        for (root_key, _) in &self.types.slots[class] {
            let f = self
                .prog
                .resolve_method(class, &root_key.1, &root_key.2)
                .and_then(|(dc, _)| self.func_index(&key(dc, &root_key.1, &root_key.2)))
                .unwrap_or_else(|| {
                    panic!(
                        "no implementation of {}.{}{} for {class}",
                        root_key.0, root_key.1, root_key.2
                    )
                });
            insns.push(I::RefFunc(self.remap_fn(f)));
        }
        insns.push(I::StructNew(self.types.vtables[class]));
        ConstExpr::extended(insns)
    }

    pub fn compile_methods(&mut self) {
        self.helper(Helper::Init);
        self.helper(Helper::ClassId);
        for k in ARR_KINDS {
            self.helper(Helper::ArrNew(k));
            if k != ArrKind::Any {
                self.helper(Helper::ArrToMem(k));
                self.helper(Helper::ArrFromMem(k));
            }
        }
        self.helper(Helper::ArrKindOf);
        self.helper(Helper::ArrLen);
        self.helper(Helper::ArrGetAny);
        self.helper(Helper::ArrSetAny);
        let methods = self.methods.clone();
        for k in methods {
            let m = self.prog.method(&k.0, &k.1, &k.2).unwrap();
            let class = self
                .prog
                .classes
                .get_key_value(k.0.as_str())
                .map(|(c, _)| *c)
                .unwrap();
            let (params, ret) = self.sig(class, m);
            let fty = self
                .types
                .func(&params, &ret.into_iter().collect::<Vec<_>>());
            self.method_types.push(fty);
            let body = FnGen::new(self, class, m, params, ret).compile();
            self.method_bodies.push(body);
        }
        while self.helper_bodies.len() < self.helpers.len() {
            let h = self.helpers[self.helper_bodies.len()].clone();
            let (params, results, body) = self.gen_helper(&h);
            let fty = self.types.func(&params, &results);
            self.helper_types.push(fty);
            self.helper_bodies.push(body);
        }
    }

    /// The name a helper is exported under, if the glue calls it.
    pub fn helper_export(h: &Helper) -> Option<String> {
        match h {
            Helper::Init => Some("init".to_owned()),
            Helper::ClassId => Some("$classId".to_owned()),
            Helper::ArrNew(k) => Some(format!("$arrNew_{}", kind_name(*k))),
            Helper::ArrToMem(k) => Some(format!("$arrToMem_{}", kind_name(*k))),
            Helper::ArrFromMem(k) => Some(format!("$arrFromMem_{}", kind_name(*k))),
            Helper::ArrKindOf => Some("$arrKind".to_owned()),
            Helper::ArrLen => Some("$arrLen".to_owned()),
            Helper::ArrGetAny => Some("$arrGet_any".to_owned()),
            Helper::ArrSetAny => Some("$arrSet_any".to_owned()),
            Helper::Outlined(n) => Some(format!("$try{n}")),
            _ => None,
        }
    }

    pub fn helper_name(h: &Helper) -> String {
        format!("$helper:{h:?}")
    }

    fn throw_call(&mut self, which: i32) -> u32 {
        self.helper(Helper::Throw(which))
    }

    fn gen_helper(&mut self, h: &Helper) -> (Vec<ValType>, Vec<ValType>, Body) {
        let explicit = self.opts.explicit_checks;
        let mut code: Vec<I<'static>> = Vec::new();
        let mut locals: Vec<ValType> = Vec::new();
        let arrayref = ValType::Ref(RefType {
            nullable: true,
            heap_type: abs_heap(AbstractHeapType::Array),
        });
        if let Helper::Outlined(n) = h {
            let (params, results, body) = self.outlined[*n as usize]
                .take()
                .expect("outlined body compiled");
            return (params, results, body);
        }
        let (params, results): (Vec<ValType>, Vec<ValType>) = match h {
            Helper::Outlined(_) => unreachable!(),
            Helper::IDiv | Helper::IRem => {
                if explicit {
                    let t = self.throw_call(THROW_ARITH);
                    code.extend([
                        I::LocalGet(1),
                        I::I32Eqz,
                        I::If(BlockType::Empty),
                        I::Call(t),
                        I::End,
                    ]);
                }
                if *h == Helper::IDiv {
                    code.extend([
                        I::LocalGet(1),
                        I::I32Const(-1),
                        I::I32Eq,
                        I::If(BlockType::Result(ValType::I32)),
                        I::I32Const(0),
                        I::LocalGet(0),
                        I::I32Sub,
                        I::Else,
                        I::LocalGet(0),
                        I::LocalGet(1),
                        I::I32DivS,
                        I::End,
                    ]);
                } else {
                    code.extend([I::LocalGet(0), I::LocalGet(1), I::I32RemS]);
                }
                (vec![ValType::I32; 2], vec![ValType::I32])
            }
            Helper::LDiv | Helper::LRem => {
                if explicit {
                    let t = self.throw_call(THROW_ARITH);
                    code.extend([
                        I::LocalGet(1),
                        I::I64Eqz,
                        I::If(BlockType::Empty),
                        I::Call(t),
                        I::End,
                    ]);
                }
                if *h == Helper::LDiv {
                    code.extend([
                        I::LocalGet(1),
                        I::I64Const(-1),
                        I::I64Eq,
                        I::If(BlockType::Result(ValType::I64)),
                        I::I64Const(0),
                        I::LocalGet(0),
                        I::I64Sub,
                        I::Else,
                        I::LocalGet(0),
                        I::LocalGet(1),
                        I::I64DivS,
                        I::End,
                    ]);
                } else {
                    code.extend([I::LocalGet(0), I::LocalGet(1), I::I64RemS]);
                }
                (vec![ValType::I64; 2], vec![ValType::I64])
            }
            Helper::LCmp => {
                code.extend([
                    I::LocalGet(0),
                    I::LocalGet(1),
                    I::I64GtS,
                    I::LocalGet(0),
                    I::LocalGet(1),
                    I::I64LtS,
                    I::I32Sub,
                ]);
                (vec![ValType::I64; 2], vec![ValType::I32])
            }
            Helper::FCmp(g) | Helper::DCmp(g) => {
                let f = matches!(h, Helper::FCmp(_));
                let (ne, ne2, gt, lt, vt) = if f {
                    (I::F32Ne, I::F32Ne, I::F32Gt, I::F32Lt, ValType::F32)
                } else {
                    (I::F64Ne, I::F64Ne, I::F64Gt, I::F64Lt, ValType::F64)
                };
                code.extend([
                    I::LocalGet(0),
                    I::LocalGet(0),
                    ne,
                    I::LocalGet(1),
                    I::LocalGet(1),
                    ne2,
                    I::I32Or,
                    I::If(BlockType::Result(ValType::I32)),
                    I::I32Const(if *g { 1 } else { -1 }),
                    I::Else,
                    I::LocalGet(0),
                    I::LocalGet(1),
                    gt,
                    I::LocalGet(0),
                    I::LocalGet(1),
                    lt,
                    I::I32Sub,
                    I::End,
                ]);
                (vec![vt; 2], vec![ValType::I32])
            }
            Helper::Throw(which) => {
                let f = self.import_fn("glue", "throw", &[ValType::I32], &[]);
                code.extend([I::I32Const(*which), I::Call(f), I::Unreachable]);
                (vec![], vec![])
            }
            Helper::ArrGet(k) => {
                let at = self.types.arr(*k);
                let get = array_get(*k, at);
                let npe = self.throw_call(THROW_NPE);
                let oob = self.throw_call(THROW_AIOOBE);
                code.extend([
                    I::Block(BlockType::Empty),
                    I::LocalGet(0),
                    I::BrOnNull(0),
                    I::ArrayLen,
                    I::LocalGet(1),
                    I::I32LeU,
                    I::If(BlockType::Empty),
                    I::Call(oob),
                    I::End,
                    I::LocalGet(0),
                    I::LocalGet(1),
                    get,
                    I::Return,
                    I::End,
                    I::Call(npe),
                    I::Unreachable,
                ]);
                (
                    vec![ref_null(at), ValType::I32],
                    vec![self.types.storage_val(*k)],
                )
            }
            Helper::ArrSet(k) => {
                let at = self.types.arr(*k);
                let npe = self.throw_call(THROW_NPE);
                let oob = self.throw_call(THROW_AIOOBE);
                code.extend([
                    I::Block(BlockType::Empty),
                    I::LocalGet(0),
                    I::BrOnNull(0),
                    I::ArrayLen,
                    I::LocalGet(1),
                    I::I32LeU,
                    I::If(BlockType::Empty),
                    I::Call(oob),
                    I::End,
                    I::LocalGet(0),
                    I::LocalGet(1),
                    I::LocalGet(2),
                    I::ArraySet(at),
                    I::Return,
                    I::End,
                    I::Call(npe),
                    I::Unreachable,
                ]);
                (
                    vec![ref_null(at), ValType::I32, self.types.storage_val(*k)],
                    vec![],
                )
            }
            Helper::ArrLen => {
                if explicit {
                    let npe = self.throw_call(THROW_NPE);
                    code.extend([
                        I::Block(BlockType::Empty),
                        I::LocalGet(0),
                        I::BrOnNull(0),
                        I::ArrayLen,
                        I::Return,
                        I::End,
                        I::Call(npe),
                        I::Unreachable,
                    ]);
                } else {
                    code.extend([I::LocalGet(0), I::ArrayLen]);
                }
                (vec![arrayref], vec![ValType::I32])
            }
            Helper::ArrayCopy => {
                // a null array: an NPE, as System.arraycopy throws (raw, a null dereference trap)
                for l in [0, 2] {
                    if explicit {
                        let npe = self.throw_call(THROW_NPE);
                        code.extend([
                            I::LocalGet(l),
                            I::RefIsNull,
                            I::If(BlockType::Empty),
                            I::Call(npe),
                            I::Unreachable,
                            I::End,
                        ]);
                    } else {
                        code.extend([I::LocalGet(l), I::RefAsNonNull, I::Drop]);
                    }
                }
                // arrays of two kinds (int[] into long[]): an ArrayStoreException, as Java throws
                let ase = self.throw_call(THROW_ASE);
                // a range outside either array (or a negative length): the exception the runtime's
                // System.arraycopy throws, before array.copy would trap
                let oob = self.throw_call(THROW_COPY_BOUNDS);
                for k in ARR_KINDS {
                    let at = self.types.arr(k);
                    let h = HeapType::Concrete(at);
                    code.extend([
                        I::LocalGet(0),
                        I::RefTestNonNull(h),
                        I::If(BlockType::Empty),
                        I::LocalGet(2),
                        I::RefTestNonNull(h),
                        I::I32Eqz,
                        I::If(BlockType::Empty),
                        I::Call(ase),
                        I::Unreachable,
                        I::End,
                        I::LocalGet(4),
                        I::LocalGet(1),
                        I::I32Or,
                        I::LocalGet(3),
                        I::I32Or,
                        I::I32Const(0),
                        I::I32LtS,
                        I::LocalGet(1),
                        I::LocalGet(0),
                        I::RefCastNonNull(h),
                        I::ArrayLen,
                        I::LocalGet(4),
                        I::I32Sub,
                        I::I32GtS,
                        I::I32Or,
                        I::LocalGet(3),
                        I::LocalGet(2),
                        I::RefCastNonNull(h),
                        I::ArrayLen,
                        I::LocalGet(4),
                        I::I32Sub,
                        I::I32GtS,
                        I::I32Or,
                        I::If(BlockType::Empty),
                        I::Call(oob),
                        I::Unreachable,
                        I::End,
                        I::LocalGet(2),
                        I::RefCastNonNull(h),
                        I::LocalGet(3),
                        I::LocalGet(0),
                        I::RefCastNonNull(h),
                        I::LocalGet(1),
                        I::LocalGet(4),
                        I::ArrayCopy {
                            array_type_index_dst: at,
                            array_type_index_src: at,
                        },
                        I::Return,
                        I::End,
                    ]);
                }
                // the source is no array of the module's
                code.extend([I::Call(ase), I::Unreachable]);
                (
                    vec![anyref(), ValType::I32, anyref(), ValType::I32, ValType::I32],
                    vec![],
                )
            }
            Helper::ArrayClone => {
                // local 1: the copy, while it is filled
                locals.push(anyref());
                if explicit {
                    let npe = self.throw_call(THROW_NPE);
                    code.extend([
                        I::LocalGet(0),
                        I::RefIsNull,
                        I::If(BlockType::Empty),
                        I::Call(npe),
                        I::Unreachable,
                        I::End,
                    ]);
                } else {
                    code.extend([I::LocalGet(0), I::RefAsNonNull, I::Drop]);
                }
                for k in ARR_KINDS {
                    let at = self.types.arr(k);
                    let h = HeapType::Concrete(at);
                    code.extend([
                        I::LocalGet(0),
                        I::RefTestNonNull(h),
                        I::If(BlockType::Empty),
                        I::LocalGet(0),
                        I::RefCastNonNull(h),
                        I::ArrayLen,
                        I::ArrayNewDefault(at),
                        I::LocalSet(1),
                        I::LocalGet(1),
                        I::RefCastNonNull(h),
                        I::I32Const(0),
                        I::LocalGet(0),
                        I::RefCastNonNull(h),
                        I::I32Const(0),
                        I::LocalGet(0),
                        I::RefCastNonNull(h),
                        I::ArrayLen,
                        I::ArrayCopy {
                            array_type_index_dst: at,
                            array_type_index_src: at,
                        },
                        I::LocalGet(1),
                        I::Return,
                        I::End,
                    ]);
                }
                code.push(I::Unreachable);
                (vec![anyref()], vec![anyref()])
            }
            Helper::New(class) => {
                let g = self.vtable_global(class);
                code.push(I::GlobalGet(g));
                let fields = self.types.fields[class].clone();
                for (_, _, vt) in fields {
                    code.push(default_value(vt));
                }
                code.push(I::StructNew(self.types.structs[class]));
                (vec![], vec![ref_nn(self.types.structs[class])])
            }
            Helper::Multi(elem, n) => {
                let k = arr_kind(elem);
                let at = self.types.arr(k);
                let a = *n;
                let i = *n + 1;
                locals.extend([ref_null(at), ValType::I32]);
                code.extend([I::LocalGet(0), I::ArrayNewDefault(at), I::LocalSet(a)]);
                if *n > 1 {
                    let ArrayElemType::Array(inner) = elem else {
                        panic!("multi-dimensional array of non-arrays");
                    };
                    let inner_h = self.helper(Helper::Multi((**inner).clone(), n - 1));
                    code.extend([
                        I::Block(BlockType::Empty),
                        I::Loop(BlockType::Empty),
                        I::LocalGet(i),
                        I::LocalGet(0),
                        I::I32GeS,
                        I::BrIf(1),
                        I::LocalGet(a),
                        I::LocalGet(i),
                    ]);
                    for d in 1..*n {
                        code.push(I::LocalGet(d));
                    }
                    code.extend([
                        I::Call(inner_h),
                        I::ArraySet(at),
                        I::LocalGet(i),
                        I::I32Const(1),
                        I::I32Add,
                        I::LocalSet(i),
                        I::Br(0),
                        I::End,
                        I::End,
                    ]);
                }
                code.push(I::LocalGet(a));
                (vec![ValType::I32; *n as usize], vec![ref_null(at)])
            }
            Helper::Init => {
                for c in self.clinit_order.clone() {
                    if let Some(f) = self.func_index(&key(&c, "<clinit>", "()V")) {
                        code.push(I::Call(f));
                    }
                }
                (vec![], vec![])
            }
            Helper::ClassId => {
                let o = self.types.object;
                let vo = self.types.vt_object;
                code.extend([
                    I::LocalGet(0),
                    I::RefTestNonNull(HeapType::Concrete(o)),
                    I::If(BlockType::Result(ValType::I32)),
                    I::LocalGet(0),
                    I::RefCastNonNull(HeapType::Concrete(o)),
                    I::StructGet {
                        struct_type_index: o,
                        field_index: 0,
                    },
                    I::StructGet {
                        struct_type_index: vo,
                        field_index: 0,
                    },
                    I::Else,
                    I::I32Const(-1),
                    I::End,
                ]);
                (vec![anyref()], vec![ValType::I32])
            }
            Helper::RefEq => {
                let eqn = ValType::Ref(RefType {
                    nullable: true,
                    heap_type: abs_heap(AbstractHeapType::Eq),
                });
                let _ = eqn;
                let eq_heap = abs_heap(AbstractHeapType::Eq);
                let same = self.import_fn("glue", "same", &[anyref(), anyref()], &[ValType::I32]);
                code.extend([
                    I::LocalGet(0),
                    I::RefTestNullable(eq_heap),
                    I::LocalGet(1),
                    I::RefTestNullable(eq_heap),
                    I::I32And,
                    I::If(BlockType::Result(ValType::I32)),
                    I::LocalGet(0),
                    I::RefCastNullable(eq_heap),
                    I::LocalGet(1),
                    I::RefCastNullable(eq_heap),
                    I::RefEq,
                    I::Else,
                    I::LocalGet(0),
                    I::LocalGet(1),
                    I::Call(same),
                    I::End,
                ]);
                (vec![anyref(), anyref()], vec![ValType::I32])
            }
            Helper::ArrGetAny => {
                let at = self.types.arr(ArrKind::Any);
                code.extend([
                    I::LocalGet(0),
                    I::RefCastNullable(HeapType::Concrete(at)),
                    I::LocalGet(1),
                    I::ArrayGet(at),
                ]);
                (vec![anyref(), ValType::I32], vec![anyref()])
            }
            Helper::ArrSetAny => {
                let at = self.types.arr(ArrKind::Any);
                code.extend([
                    I::LocalGet(0),
                    I::RefCastNullable(HeapType::Concrete(at)),
                    I::LocalGet(1),
                    I::LocalGet(2),
                    I::ArraySet(at),
                ]);
                (vec![anyref(), ValType::I32, anyref()], vec![])
            }
            Helper::ArrNew(k) => {
                let at = self.types.arr(*k);
                code.extend([I::LocalGet(0), I::ArrayNewDefault(at)]);
                (vec![ValType::I32], vec![ref_nn(at)])
            }
            Helper::ArrKindOf => {
                for (index, k) in ARR_KINDS.into_iter().enumerate() {
                    let at = self.types.arr(k);
                    code.extend([
                        I::LocalGet(0),
                        I::RefTestNonNull(HeapType::Concrete(at)),
                        I::If(BlockType::Empty),
                        I::I32Const(index as i32 + 1),
                        I::Return,
                        I::End,
                    ]);
                }
                code.push(I::I32Const(0));
                (vec![anyref()], vec![ValType::I32])
            }
            Helper::ArrToMem(k) | Helper::ArrFromMem(k) => {
                // (array, offset, length, address): element offset+i <-> memory address + i*size
                let at = self.types.arr(*k);
                let to_mem = matches!(h, Helper::ArrToMem(_));
                let (size, log) = match k {
                    ArrKind::I8 | ArrKind::U8 => (1, 0),
                    ArrKind::I16 | ArrKind::U16 => (2, 1),
                    ArrKind::I32 | ArrKind::F32 => (4, 2),
                    _ => (8, 3),
                };
                let mem = MemArg {
                    offset: 0,
                    align: log,
                    target: MemArgTarget::Memory(NATIVE_MEMORY),
                    ordering: None,
                };
                let i = 4;
                let arr = 5;
                locals.extend([ValType::I32, ref_null(at)]);
                code.extend([
                    I::LocalGet(0),
                    I::RefCastNullable(HeapType::Concrete(at)),
                    I::LocalSet(arr),
                ]);
                code.extend([
                    I::Block(BlockType::Empty),
                    I::Loop(BlockType::Empty),
                    I::LocalGet(i),
                    I::LocalGet(2),
                    I::I32GeS,
                    I::BrIf(1),
                    // address
                    I::LocalGet(3),
                    I::LocalGet(i),
                    I::I32Const(size),
                    I::I32Mul,
                    I::I32Add,
                ]);
                if to_mem {
                    code.extend([I::LocalGet(arr), I::LocalGet(1), I::LocalGet(i), I::I32Add]);
                    code.push(match k {
                        ArrKind::I8 | ArrKind::U8 | ArrKind::I16 | ArrKind::U16 => I::ArrayGetU(at),
                        _ => I::ArrayGet(at),
                    });
                    code.push(match k {
                        ArrKind::I8 | ArrKind::U8 => I::I32Store8(mem),
                        ArrKind::I16 | ArrKind::U16 => I::I32Store16(mem),
                        ArrKind::I32 => I::I32Store(mem),
                        ArrKind::I64 => I::I64Store(mem),
                        ArrKind::F32 => I::F32Store(mem),
                        _ => I::F64Store(mem),
                    });
                } else {
                    let tmp = 6;
                    let vt = self.types.storage_val(*k);
                    locals.push(vt);
                    code.push(match k {
                        ArrKind::I8 | ArrKind::U8 => I::I32Load8U(mem),
                        ArrKind::I16 | ArrKind::U16 => I::I32Load16U(mem),
                        ArrKind::I32 => I::I32Load(mem),
                        ArrKind::I64 => I::I64Load(mem),
                        ArrKind::F32 => I::F32Load(mem),
                        _ => I::F64Load(mem),
                    });
                    code.extend([
                        I::LocalSet(tmp),
                        I::LocalGet(arr),
                        I::LocalGet(1),
                        I::LocalGet(i),
                        I::I32Add,
                        I::LocalGet(tmp),
                        I::ArraySet(at),
                    ]);
                }
                code.extend([
                    I::LocalGet(i),
                    I::I32Const(1),
                    I::I32Add,
                    I::LocalSet(i),
                    I::Br(0),
                    I::End,
                    I::End,
                ]);
                (
                    vec![anyref(), ValType::I32, ValType::I32, ValType::I32],
                    vec![],
                )
            }
        };
        code.push(I::End);
        (params, results, Body { locals, code })
    }
}

fn compress_locals(locals: &[ValType]) -> Vec<(u32, ValType)> {
    let mut out: Vec<(u32, ValType)> = Vec::new();
    for &l in locals {
        match out.last_mut() {
            Some((n, t)) if *t == l => *n += 1,
            _ => out.push((1, l)),
        }
    }
    out
}

fn default_value(vt: ValType) -> I<'static> {
    match vt {
        ValType::I32 => I::I32Const(0),
        ValType::I64 => I::I64Const(0),
        ValType::F32 => I::F32Const(0.0f32.into()),
        ValType::F64 => I::F64Const(0.0f64.into()),
        ValType::Ref(r) => I::RefNull(r.heap_type),
        ValType::V128 => I::V128Const(0),
    }
}

fn default_const(vt: ValType) -> ConstExpr {
    match vt {
        ValType::I32 => ConstExpr::i32_const(0),
        ValType::I64 => ConstExpr::i64_const(0),
        ValType::F32 => ConstExpr::f32_const(0.0f32.into()),
        ValType::F64 => ConstExpr::f64_const(0.0f64.into()),
        ValType::Ref(r) => ConstExpr::ref_null(r.heap_type),
        ValType::V128 => ConstExpr::v128_const(0),
    }
}

fn bucket_of(t: &IrType) -> TypeBucket {
    match t {
        IrType::Int => TypeBucket::Int,
        IrType::Long => TypeBucket::Long,
        IrType::Float => TypeBucket::Float,
        IrType::Double => TypeBucket::Double,
        _ => TypeBucket::Ref,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum LKey {
    Local(LocalVar),
    Temp(u32),
    Stack(StackReg),
}

struct Frame {
    id: u32,
    brk: bool,
    cont: bool,
    brk_labels: Vec<u32>,
    cont_labels: Vec<u32>,
}

struct FnGen<'g, 'p> {
    g: &'g mut Gen<'p>,
    class: &'p str,
    m: &'p Method,
    params: Vec<ValType>,
    locals: Vec<ValType>,
    lmap: HashMap<LKey, u32>,
    code: Vec<I<'static>>,
    frames: Vec<Frame>,
    next_id: u32,
    ret: Option<ValType>,
    this_local: Option<u32>,
    scratch: HashMap<(ValType, u8), u32>,
    /// Set while compiling a try body as its own function.
    outline: Option<Outline>,
    /// Explicit checks for this stretch (a trap-mode try body whose only traps are its own
    /// array, field and division checks: they throw the Java exceptions, so no trampoline).
    local_explicit: bool,
    /// Where the value being coerced comes from and goes, for a boxing warning.
    site: Option<String>,
}

/// A try body compiled as its own function: its params, results and body.
type OutlinedFn = (Vec<ValType>, Vec<ValType>, Body);

/// A jump out of an outlined try body, which the caller makes.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Exit {
    Break(Option<u32>),
    Continue(Option<u32>),
}

struct Outline {
    /// The captured locals, in parameter and result order.
    captured: Vec<u32>,
    ret_local: Option<u32>,
    exits: Vec<Exit>,
    /// Locals also stored, on every assignment, into a box the caller restores them from when
    /// the body throws: local -> (box parameter, index, kind).
    through: HashMap<u32, (u32, i32, ArrKind)>,
}

/// The kind of box array that holds a local of this type.
fn box_kind(t: ValType) -> ArrKind {
    match t {
        ValType::I32 => ArrKind::I32,
        ValType::I64 => ArrKind::I64,
        ValType::F32 => ArrKind::F32,
        ValType::F64 => ArrKind::F64,
        _ => ArrKind::Any,
    }
}

fn is_extern_ref(t: ValType) -> bool {
    matches!(t, ValType::Ref(r) if matches!(r.heap_type, HeapType::Abstract { ty: AbstractHeapType::Extern | AbstractHeapType::NoExtern, .. }))
}

/// How many times each local, temp and stack register appears in `body` (read or written).
fn key_uses(body: &[StructuredStmt]) -> HashMap<LKey, usize> {
    let mut n: HashMap<LKey, usize> = HashMap::new();
    walk(body, &mut |node| {
        let k = match node {
            Node::Expr(IrExpr::Local(lv, _)) => LKey::Local(*lv),
            Node::Expr(IrExpr::Temp(id, _)) => LKey::Temp(*id),
            Node::Expr(IrExpr::StackReg(r, _)) => LKey::Stack(*r),
            Node::Expr(IrExpr::PostIncLocal { var, .. }) => LKey::Local(*var),
            Node::Stmt(IrStmt::AssignLocal { dst, .. }) => LKey::Local(*dst),
            Node::Stmt(IrStmt::AssignTemp { id, .. }) => LKey::Temp(*id),
            Node::Stmt(IrStmt::AssignStackReg { reg, .. }) => LKey::Stack(*reg),
            _ => return,
        };
        *n.entry(k).or_insert(0) += 1;
    });
    n
}

fn is_trivially_nonnull(e: &IrExpr) -> bool {
    matches!(
        e,
        IrExpr::This(_) | IrExpr::NewObject { .. } | IrExpr::Alloc(_)
    )
}

fn is_require_non_null(m: &MemberRef) -> bool {
    m.owner == "java/util/Objects"
        && m.name == "requireNonNull"
        && m.descriptor == "(Ljava/lang/Object;)Ljava/lang/Object;"
}

impl<'g, 'p> FnGen<'g, 'p> {
    fn new(
        g: &'g mut Gen<'p>,
        class: &'p str,
        m: &'p Method,
        params: Vec<ValType>,
        ret: Option<ValType>,
    ) -> Self {
        FnGen {
            g,
            class,
            m,
            params,
            locals: Vec::new(),
            lmap: HashMap::new(),
            code: Vec::new(),
            frames: Vec::new(),
            next_id: 0,
            ret,
            this_local: None,
            scratch: HashMap::new(),
            outline: None,
            local_explicit: false,
            site: None,
        }
    }

    /// Whether array, field and division accesses get explicit checks here.
    fn explicit(&self) -> bool {
        self.g.opts.explicit_checks || self.local_explicit
    }

    /// Compiles a try body as a function: `(this?, captured..., boxes...) -> (exit, return
    /// value?, captured...)`. Exit 0 is falling off the end, 1 a return, 2+ a jump in `exits`.
    /// Each local in `boxes` is also stored into its box whenever it is assigned.
    fn compile_outlined(
        mut self,
        body: &[StructuredStmt],
        has_this: bool,
        captured: &[LKey],
        outs: &[LKey],
        boxes: &[(ArrKind, Vec<LKey>)],
    ) -> (Body, Vec<Exit>) {
        let mut idx = 0u32;
        if has_this {
            self.this_local = Some(0);
            idx = 1;
        }
        for k in captured {
            self.lmap.insert(*k, idx);
            idx += 1;
        }
        let mut through: HashMap<u32, (u32, i32, ArrKind)> = HashMap::new();
        for (kind, keys) in boxes {
            for (j, k) in keys.iter().enumerate() {
                through.insert(self.lmap[k], (idx, j as i32, *kind));
            }
            idx += 1;
        }
        let cap: Vec<u32> = outs.iter().map(|k| self.lmap[k]).collect();
        let ret_local = self.ret.map(|t| self.new_local(t));
        self.outline = Some(Outline {
            captured: cap,
            ret_local,
            exits: Vec::new(),
            through,
        });
        self.stmts(body);
        self.emit_exit(0);
        self.code.push(I::End);
        let outline = self.outline.take().unwrap();
        if !outline.through.is_empty() {
            // after each assignment of a boxed local, its value into the box too (every path
            // that sets one: assignments, a nested body's results and restores, a catch's
            // exception register)
            let code = std::mem::take(&mut self.code);
            for ins in code {
                let set = match ins {
                    I::LocalSet(i) | I::LocalTee(i) => Some(i),
                    _ => None,
                };
                self.code.push(ins);
                if let Some(i) = set
                    && let Some(&(b, j, kind)) = outline.through.get(&i)
                {
                    let at = self.g.types.arr(kind);
                    self.code
                        .extend([I::LocalGet(b), I::I32Const(j), I::LocalGet(i)]);
                    if is_extern_ref(self.local_ty(i)) {
                        self.code.push(I::AnyConvertExtern);
                    }
                    self.code.push(I::ArraySet(at));
                }
            }
        }
        (
            Body {
                locals: self.locals,
                code: self.code,
            },
            outline.exits,
        )
    }

    /// Leaves an outlined try body with an exit code, the return value and the captured locals.
    fn emit_exit(&mut self, code: i32) {
        let (ret_local, captured) = {
            let o = self.outline.as_ref().expect("in an outlined body");
            (o.ret_local, o.captured.clone())
        };
        self.code.push(I::I32Const(code));
        if let Some(rt) = self.ret {
            match (code, ret_local) {
                (1, Some(l)) => self.code.push(I::LocalGet(l)),
                _ => self.code.push(default_value(rt)),
            }
        }
        for c in captured {
            self.code.push(I::LocalGet(c));
        }
        self.code.push(I::Return);
    }

    /// A break or continue: a branch, or (out of an outlined try body) an exit the caller takes.
    fn jump(&mut self, cont: bool, label: Option<u32>) {
        if let Some(d) = self.find_target(cont, label) {
            self.code.push(I::Br(d));
            return;
        }
        let name = self.name();
        let Some(o) = self.outline.as_mut() else {
            panic!(
                "{name}: no target for {} {label:?}",
                if cont { "continue" } else { "break" }
            );
        };
        let e = if cont {
            Exit::Continue(label)
        } else {
            Exit::Break(label)
        };
        let i = match o.exits.iter().position(|x| *x == e) {
            Some(i) => i,
            None => {
                o.exits.push(e);
                o.exits.len() - 1
            }
        };
        self.emit_exit(2 + i as i32);
    }

    /// Returns the value in `t_ret` (or nothing), from a method or an outlined body.
    fn return_from(&mut self, t_ret: Option<u32>) {
        if self.outline.is_some() {
            let rl = self.outline.as_ref().unwrap().ret_local;
            if let (Some(t), Some(rl)) = (t_ret, rl) {
                self.code.extend([I::LocalGet(t), I::LocalSet(rl)]);
            }
            self.emit_exit(1);
        } else {
            if let Some(t) = t_ret {
                self.code.push(I::LocalGet(t));
            }
            self.code.push(I::Return);
        }
    }

    fn name(&self) -> String {
        format!("{}.{}{}", self.class, self.m.name, self.m.descriptor)
    }

    /// A scratch local of this type (slot `n` of several live at once), shared by all the
    /// inline checks of the function.
    fn scratch(&mut self, t: ValType, n: u8) -> u32 {
        if let Some(&i) = self.scratch.get(&(t, n)) {
            return i;
        }
        let i = self.new_local(t);
        self.scratch.insert((t, n), i);
        i
    }

    fn new_local(&mut self, t: ValType) -> u32 {
        self.locals.push(t);
        (self.params.len() + self.locals.len() - 1) as u32
    }

    fn local_ty(&self, idx: u32) -> ValType {
        let i = idx as usize;
        if i < self.params.len() {
            self.params[i]
        } else {
            self.locals[i - self.params.len()]
        }
    }

    fn local(&mut self, k: LKey, hint: Option<&IrType>) -> u32 {
        if let Some(&i) = self.lmap.get(&k) {
            return i;
        }
        let t = match (hint, k) {
            (Some(t), _) => self.g.types.val_of_ir(t),
            (None, LKey::Local(LocalVar { bucket, .. }) | LKey::Stack(StackReg { bucket, .. })) => {
                bucket_default(bucket)
            }
            (None, LKey::Temp(_)) => anyref(),
        };
        let i = self.new_local(t);
        self.lmap.insert(k, i);
        i
    }

    fn compile(mut self) -> Body {
        let class = self.class;
        let m = self.m;
        let mut n = 0u32;
        if !m.is_static() {
            let tc = self.g.this_class(class, m);
            if tc != class {
                let t = self.g.types.class_ref(class);
                let l = self.new_local(t);
                self.code.push(I::LocalGet(0));
                self.coerce(Ty::Val(self.params[0]), t);
                self.code.push(I::LocalSet(l));
                self.this_local = Some(l);
            } else {
                self.this_local = Some(0);
            }
            n = 1;
        }
        for p in &m.params {
            let lv = LocalVar {
                slot: p.slot,
                bucket: bucket_of(&p.ir_type),
            };
            self.lmap.insert(LKey::Local(lv), n);
            n += 1;
        }
        for (lv, t) in &m.locals {
            if !self.lmap.contains_key(&LKey::Local(*lv)) {
                let vt = self.g.types.val_of_ir(t);
                let i = self.new_local(vt);
                self.lmap.insert(LKey::Local(*lv), i);
            }
        }
        for (sr, t) in &m.stack_regs {
            let vt = self.g.types.val_of_ir(t);
            let i = self.new_local(vt);
            self.lmap.insert(LKey::Stack(*sr), i);
        }
        let body = m.body.as_ref().unwrap();
        self.prescan(body);
        self.stmts(body);
        if self.ret.is_some() {
            self.code.push(I::Unreachable);
        }
        self.code.push(I::End);
        Body {
            locals: self.locals,
            code: self.code,
        }
    }

    /// Locals the lifter did not declare (hoisted reads, shared array reads) take the type of
    /// what is assigned to them.
    fn prescan(&mut self, body: &[StructuredStmt]) {
        let mut seen: BTreeMap<LocalVar, Vec<IrType>> = BTreeMap::new();
        walk(body, &mut |n| match n {
            Node::Stmt(IrStmt::AssignLocal { dst, value }) => {
                seen.entry(*dst).or_default().push(value.ty());
            }
            Node::Expr(IrExpr::PostIncLocal { var, .. }) => {
                seen.entry(*var).or_default().push(IrType::Int);
            }
            _ => {}
        });
        for (lv, tys) in seen {
            if self.lmap.contains_key(&LKey::Local(lv)) {
                continue;
            }
            let vt = if lv.bucket != TypeBucket::Ref {
                bucket_default(lv.bucket)
            } else {
                self.common_ref(&tys)
            };
            let i = self.new_local(vt);
            self.lmap.insert(LKey::Local(lv), i);
        }
    }

    fn common_ref(&self, tys: &[IrType]) -> ValType {
        let tys: Vec<&IrType> = tys.iter().filter(|t| !matches!(t, IrType::Null)).collect();
        let Some(first) = tys.first() else {
            return anyref();
        };
        if tys.iter().all(|t| t == first) {
            return self.g.types.val_of_ir(first);
        }
        // nearest common superclass of internal classes
        let classes: Option<Vec<&str>> = tys
            .iter()
            .map(|t| match t {
                IrType::Ref(c) if self.g.prog.is_object_class(c) => Some(c.as_str()),
                _ => None,
            })
            .collect();
        if let Some(cs) = classes {
            for anc in self.g.prog.ancestors(cs[0]) {
                if cs.iter().all(|c| self.g.prog.is_subclass(c, anc)) {
                    return self.g.types.class_ref(anc);
                }
            }
        }
        anyref()
    }

    // ---- control frames ----

    fn open(
        &mut self,
        ins: I<'static>,
        brk: bool,
        cont: bool,
        brk_labels: Vec<u32>,
        cont_labels: Vec<u32>,
    ) -> u32 {
        self.code.push(ins);
        let id = self.next_id;
        self.next_id += 1;
        self.frames.push(Frame {
            id,
            brk,
            cont,
            brk_labels,
            cont_labels,
        });
        id
    }

    fn close(&mut self) {
        self.code.push(I::End);
        self.frames.pop();
    }

    fn depth(&self, id: u32) -> u32 {
        let pos = self
            .frames
            .iter()
            .rposition(|f| f.id == id)
            .expect("frame is open");
        (self.frames.len() - 1 - pos) as u32
    }

    fn find_target(&self, cont: bool, label: Option<u32>) -> Option<u32> {
        let pos = self.frames.iter().rposition(|f| match (cont, label) {
            (false, None) => f.brk,
            (true, None) => f.cont,
            (false, Some(l)) => f.brk_labels.contains(&l),
            (true, Some(l)) => f.cont_labels.contains(&l),
        })?;
        Some((self.frames.len() - 1 - pos) as u32)
    }

    // ---- types ----

    fn coerce(&mut self, from: Ty, to: ValType) {
        let f = match from {
            Ty::Never => return,
            Ty::Void => panic!("{}: a void value used as {to:?}", self.name()),
            Ty::Val(f) => f,
        };
        if f == to {
            return;
        }
        match (f, to) {
            (ValType::Ref(fr), ValType::Ref(tr)) => {
                let types = &self.g.types;
                if types.is_sub(fr, tr) {
                    return;
                }
                let is_extern = |h: HeapType| {
                    matches!(
                        h,
                        HeapType::Abstract {
                            ty: AbstractHeapType::Extern | AbstractHeapType::NoExtern,
                            ..
                        }
                    )
                };
                if is_extern(fr.heap_type) && !is_extern(tr.heap_type) {
                    self.code.push(I::AnyConvertExtern);
                    if !self.g.types.is_sub(RefType::ANYREF, tr) {
                        self.cast(tr);
                    }
                } else if !is_extern(fr.heap_type) && is_extern(tr.heap_type) {
                    self.code.push(I::ExternConvertAny);
                } else if fr.nullable
                    && !tr.nullable
                    && types.is_sub_heap(fr.heap_type, tr.heap_type)
                {
                    self.code.push(I::RefAsNonNull);
                } else {
                    self.cast(tr);
                }
            }
            (ValType::Ref(_), num) | (num, ValType::Ref(_)) if !matches!(num, ValType::Ref(_)) => {
                // a number where TypeScript holds it as `unknown` (or the reverse): a JS number
                // boxed by the glue
                let any = anyref();
                let boxing = matches!(to, ValType::Ref(_));
                let (name, num_ty) = match num {
                    ValType::I64 => (if boxing { "box_j" } else { "unbox_j" }, ValType::I64),
                    ValType::I32 => (if boxing { "box_i" } else { "unbox_i" }, ValType::I32),
                    _ => (if boxing { "box_d" } else { "unbox_d" }, ValType::F64),
                };
                if boxing {
                    if num == ValType::F32 {
                        self.code.push(I::F64PromoteF32);
                    }
                    let f = self.g.import_fn("glue", name, &[num_ty], &[any]);
                    self.code.push(I::Call(f));
                    if to != any {
                        self.coerce(Ty::Val(any), to);
                    }
                } else {
                    if f != any {
                        self.coerce(Ty::Val(f), any);
                    }
                    let f = self.g.import_fn("glue", name, &[any], &[num_ty]);
                    self.code.push(I::Call(f));
                    if num == ValType::F32 {
                        self.code.push(I::F32DemoteF64);
                    }
                }
                let site = self
                    .site
                    .take()
                    .map(|s| format!(": {s}"))
                    .unwrap_or_default();
                let w = format!(
                    "boxing {} -> {} in {}{site}",
                    vt_name(f),
                    vt_name(to),
                    self.name()
                );
                self.g.warn(w);
            }
            (from, to) => {
                let conv: &[I<'static>] = match (from, to) {
                    (ValType::I32, ValType::I64) => &[I::I64ExtendI32S],
                    (ValType::I64, ValType::I32) => &[I::I32WrapI64],
                    (ValType::I32, ValType::F32) => &[I::F32ConvertI32S],
                    (ValType::I32, ValType::F64) => &[I::F64ConvertI32S],
                    (ValType::F32, ValType::F64) => &[I::F64PromoteF32],
                    (ValType::F64, ValType::F32) => &[I::F32DemoteF64],
                    _ => panic!("{}: cannot convert {from:?} to {to:?}", self.name()),
                };
                self.code.extend(conv.iter().cloned());
                let w = format!("numeric conversion {from:?} -> {to:?} in {}", self.name());
                self.g.warn(w);
            }
        }
    }

    fn cast(&mut self, tr: RefType) {
        self.code.push(if tr.nullable {
            I::RefCastNullable(tr.heap_type)
        } else {
            I::RefCastNonNull(tr.heap_type)
        });
    }

    fn value(&mut self, e: &IrExpr, to: ValType) {
        self.value_to(e, to, &|| "value".into());
    }

    /// `value`, naming where it goes (`dst`) in a boxing warning.
    fn value_to(&mut self, e: &IrExpr, to: ValType, dst: &dyn Fn() -> String) {
        let t = self.expr(e);
        self.note_site(t, to, e, dst);
        self.coerce(t, to);
        self.site = None;
    }

    fn note_site(&mut self, t: Ty, to: ValType, e: &IrExpr, dst: &dyn Fn() -> String) {
        if let Ty::Val(f) = t
            && matches!(f, ValType::Ref(_)) != matches!(to, ValType::Ref(_))
        {
            self.site = Some(format!("{} -> {}", describe(e), dst()));
        }
    }

    fn drop_value(&mut self, t: Ty) {
        if let Ty::Val(_) = t {
            self.code.push(I::Drop);
        }
    }

    // ---- statements ----

    fn stmts(&mut self, ss: &[StructuredStmt]) {
        for s in ss {
            self.stmt(s, Vec::new());
        }
    }

    fn stmt(&mut self, s: &StructuredStmt, labels: Vec<u32>) {
        let owns_labels = matches!(
            s,
            StructuredStmt::While { .. }
                | StructuredStmt::For { .. }
                | StructuredStmt::DoWhile { .. }
                | StructuredStmt::Loop { .. }
                | StructuredStmt::Switch { .. }
                | StructuredStmt::Labeled { .. }
        );
        if !labels.is_empty() && !owns_labels {
            self.open(I::Block(BlockType::Empty), false, false, labels, Vec::new());
            self.stmt(s, Vec::new());
            self.close();
            return;
        }
        match s {
            StructuredStmt::Ir(st) => self.ir_stmt(st),
            StructuredStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.cond(cond);
                self.open(
                    I::If(BlockType::Empty),
                    false,
                    false,
                    Vec::new(),
                    Vec::new(),
                );
                self.stmts(then_body);
                if !else_body.is_empty() {
                    self.code.push(I::Else);
                    self.stmts(else_body);
                }
                self.close();
            }
            StructuredStmt::While { cond, body } => {
                let b = self.open(
                    I::Block(BlockType::Empty),
                    true,
                    false,
                    labels.clone(),
                    Vec::new(),
                );
                let l = self.open(I::Loop(BlockType::Empty), false, true, Vec::new(), labels);
                self.cond(cond);
                self.code.push(I::I32Eqz);
                self.code.push(I::BrIf(self.depth(b)));
                self.stmts(body);
                self.code.push(I::Br(self.depth(l)));
                self.close();
                self.close();
            }
            StructuredStmt::For {
                init,
                cond,
                step,
                body,
            } => {
                if let Some(i) = init {
                    self.ir_stmt(i);
                }
                let b = self.open(
                    I::Block(BlockType::Empty),
                    true,
                    false,
                    labels.clone(),
                    Vec::new(),
                );
                let top = self.open(
                    I::Loop(BlockType::Empty),
                    false,
                    false,
                    Vec::new(),
                    Vec::new(),
                );
                self.cond(cond);
                self.code.push(I::I32Eqz);
                self.code.push(I::BrIf(self.depth(b)));
                self.open(I::Block(BlockType::Empty), false, true, Vec::new(), labels);
                self.stmts(body);
                self.close();
                if let Some(st) = step {
                    self.ir_stmt(st);
                }
                self.code.push(I::Br(self.depth(top)));
                self.close();
                self.close();
            }
            StructuredStmt::DoWhile { body, cond } => {
                self.open(
                    I::Block(BlockType::Empty),
                    true,
                    false,
                    labels.clone(),
                    Vec::new(),
                );
                let top = self.open(
                    I::Loop(BlockType::Empty),
                    false,
                    false,
                    Vec::new(),
                    Vec::new(),
                );
                self.open(I::Block(BlockType::Empty), false, true, Vec::new(), labels);
                self.stmts(body);
                self.close();
                self.cond(cond);
                self.code.push(I::BrIf(self.depth(top)));
                self.close();
                self.close();
            }
            StructuredStmt::Loop { body } => {
                self.open(
                    I::Block(BlockType::Empty),
                    true,
                    false,
                    labels.clone(),
                    Vec::new(),
                );
                let top = self.open(I::Loop(BlockType::Empty), false, true, Vec::new(), labels);
                self.stmts(body);
                self.code.push(I::Br(self.depth(top)));
                self.close();
                self.close();
            }
            StructuredStmt::Switch {
                expr,
                cases,
                default,
            } => self.switch(expr, cases, default, labels),
            StructuredStmt::TryCatch { try_body, catches } => self.try_catch(try_body, catches),
            StructuredStmt::Labeled { label, body } => {
                let mut ls = labels;
                ls.push(*label);
                self.stmt(body, ls);
            }
            StructuredStmt::Block(body) => self.stmts(body),
            StructuredStmt::Break => self.jump(false, None),
            StructuredStmt::BreakLabel(l) => self.jump(false, Some(*l)),
            StructuredStmt::Continue => self.jump(true, None),
            StructuredStmt::ContinueLabel(l) => self.jump(true, Some(*l)),
            StructuredStmt::Return(v) => {
                if let Some(e) = v {
                    let rt = self.ret.expect("value returned from a void method");
                    self.value_to(e, rt, &|| "return".into());
                }
                if let Some(o) = &self.outline {
                    if let Some(rl) = o.ret_local {
                        self.code.push(I::LocalSet(rl));
                    }
                    self.emit_exit(1);
                } else {
                    self.code.push(I::Return);
                }
            }
            StructuredStmt::ReturnBool(c) => {
                self.cond(c);
                if let Some(o) = &self.outline {
                    if let Some(rl) = o.ret_local {
                        self.code.push(I::LocalSet(rl));
                    }
                    self.emit_exit(1);
                } else {
                    self.code.push(I::Return);
                }
            }
            StructuredStmt::Throw(e) => {
                // exceptions are JS objects, thrown with WebAssembly.JSTag (tag 0)
                self.value(e, anyref());
                self.code.push(I::ExternConvertAny);
                self.code.push(I::Throw(0));
            }
            StructuredStmt::Dispatch { .. } => {
                panic!(
                    "{}: $pc dispatch is not supported by the speed test",
                    self.name()
                )
            }
        }
    }

    fn switch(
        &mut self,
        expr: &IrExpr,
        cases: &[(Vec<i32>, Vec<StructuredStmt>)],
        default: &[StructuredStmt],
        labels: Vec<u32>,
    ) {
        let b = self.open(I::Block(BlockType::Empty), true, false, labels, Vec::new());
        let d = self.open(
            I::Block(BlockType::Empty),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        let n = cases.len();
        let mut ids = vec![0u32; n];
        for i in (0..n).rev() {
            ids[i] = self.open(
                I::Block(BlockType::Empty),
                false,
                false,
                Vec::new(),
                Vec::new(),
            );
        }
        self.value(expr, ValType::I32);
        let keys: Vec<(i32, usize)> = cases
            .iter()
            .enumerate()
            .flat_map(|(i, (ks, _))| ks.iter().map(move |k| (*k, i)))
            .collect();
        let dense = match (
            keys.iter().map(|k| k.0).min(),
            keys.iter().map(|k| k.0).max(),
        ) {
            (Some(lo), Some(hi)) => {
                let span = hi as i64 - lo as i64 + 1;
                (span <= 64 || span <= 4 * keys.len() as i64).then_some((lo, hi))
            }
            _ => None,
        };
        if let Some((lo, hi)) = dense {
            if lo != 0 {
                self.code.push(I::I32Const(lo));
                self.code.push(I::I32Sub);
            }
            let dd = self.depth(d);
            let targets: Vec<u32> = (lo..=hi)
                .map(|v| match keys.iter().find(|k| k.0 == v) {
                    Some((_, i)) => self.depth(ids[*i]),
                    None => dd,
                })
                .collect();
            self.code.push(I::BrTable(Cow::Owned(targets), dd));
        } else {
            let t = self.new_local(ValType::I32);
            self.code.push(I::LocalSet(t));
            for (k, i) in &keys {
                self.code.push(I::LocalGet(t));
                self.code.push(I::I32Const(*k));
                self.code.push(I::I32Eq);
                self.code.push(I::BrIf(self.depth(ids[*i])));
            }
            self.code.push(I::Br(self.depth(d)));
        }
        for (_, body) in cases.iter() {
            self.close();
            self.stmts(body);
            self.code.push(I::Br(self.depth(b)));
        }
        self.close();
        self.stmts(default);
        self.close();
    }

    fn try_catch(&mut self, try_body: &[StructuredStmt], catches: &[StructuredCatch]) {
        if let [c] = catches
            && c.catch_type.as_deref() == Some(FINALLY_CATCH)
        {
            // only `synchronized` releases, which are no-ops on one thread
            let only_monitors = c
                .body
                .iter()
                .all(|s| matches!(s, StructuredStmt::Ir(IrStmt::MonitorExit(_))));
            if !only_monitors {
                let w = format!(
                    "finally body treated as normal-path only in {}",
                    self.name()
                );
                self.g.warn(w);
            }
            self.stmts(try_body);
            if !only_monitors {
                self.stmts(&c.body);
            }
            return;
        }
        // `$checked`: the catch (a catch-all here, the TypeScript tests what it takes) takes only
        // checked exceptions, which no trap becomes
        let checked_only = catches
            .iter()
            .all(|c| c.catch_type.as_deref() == Some(CHECKED_CATCH));
        if self.g.opts.explicit_checks || checked_only || !may_trap(self.g.prog, try_body) {
            // explicit checks throw catchable exceptions; a body that cannot trap, or whose catch
            // takes no trap's exception, needs no trampoline
            self.try_catch_with(catches, |s| s.stmts(try_body));
        } else if traps_only_locally(try_body) {
            // its only traps are its own array, field and division accesses (no calls): checked
            // there, they throw the Java exceptions the catch takes (a per-element
            // `try { a[i] = b[j] } catch (AIOOBE)` in Vorbis decoding ran a trampoline per sample)
            self.try_catch_with(catches, |s| {
                let saved = s.local_explicit;
                s.local_explicit = true;
                s.stmts(try_body);
                s.local_explicit = saved;
            });
        } else {
            self.try_catch_outlined(try_body, catches);
        }
    }

    /// Trap mode: the try body runs as its own function, entered through a JS trampoline that
    /// turns a wasm trap (bounds, null, divide, cast) into the Java exception, which the catch
    /// below then takes. Array accesses stay bare everywhere else.
    fn try_catch_outlined(&mut self, try_body: &[StructuredStmt], catches: &[StructuredCatch]) {
        let mut keys: Vec<(LKey, IrType)> = Vec::new();
        {
            let mut add = |k: LKey, t: IrType| {
                if !keys.iter().any(|(x, _)| *x == k) {
                    keys.push((k, t));
                }
            };
            walk(try_body, &mut |n| match n {
                Node::Expr(IrExpr::Local(lv, t)) => add(LKey::Local(*lv), t.clone()),
                Node::Expr(IrExpr::Temp(id, t)) => add(LKey::Temp(*id), t.clone()),
                Node::Expr(IrExpr::StackReg(r, t)) => add(LKey::Stack(*r), t.clone()),
                Node::Expr(IrExpr::PostIncLocal { var, .. }) => add(LKey::Local(*var), IrType::Int),
                Node::Stmt(IrStmt::AssignLocal { dst, value }) => {
                    add(LKey::Local(*dst), value.ty())
                }
                Node::Stmt(IrStmt::AssignTemp { id, ty, .. }) => add(LKey::Temp(*id), ty.clone()),
                Node::Stmt(IrStmt::AssignStackReg { reg, ty, .. }) => {
                    add(LKey::Stack(*reg), ty.clone())
                }
                _ => {}
            });
        }
        // a nested try sets the exception register
        let s0 = LKey::Stack(StackReg {
            slot: 0,
            bucket: TypeBucket::Ref,
        });
        if self.lmap.contains_key(&s0) && !keys.iter().any(|(k, _)| *k == s0) {
            keys.push((s0, IrType::Ref("java/lang/Object".to_owned())));
        }
        type CapturedLocal = (LKey, u32, ValType);
        let captured: Vec<CapturedLocal> = keys
            .iter()
            .map(|(k, t)| {
                let i = self.local(*k, Some(t));
                (*k, i, self.local_ty(i))
            })
            .collect();
        let written = written_keys(try_body, self.lmap.contains_key(&s0).then_some(s0));
        let outs: Vec<CapturedLocal> = captured
            .iter()
            .filter(|c| written.contains(&c.0))
            .copied()
            .collect();
        // A body that throws (a trap always does) returns none of the locals it set, yet a Java
        // catch, and the code after it, sees what the try assigned before the throw. So each local
        // the body writes that the method also uses outside the body goes, on every assignment,
        // into a box made here from the values on entry, which the catch path restores from.
        let in_body = key_uses(try_body);
        let in_method = self.m.body.as_deref().map(key_uses).unwrap_or_default();
        let mut boxes: Vec<(ArrKind, Vec<CapturedLocal>)> = Vec::new();
        for c in &outs {
            if in_method.get(&c.0).copied().unwrap_or(0) <= in_body.get(&c.0).copied().unwrap_or(0)
            {
                continue;
            }
            let kind = box_kind(c.2);
            match boxes.iter_mut().find(|b| b.0 == kind) {
                Some(b) => b.1.push(*c),
                None => boxes.push((kind, vec![*c])),
            }
        }
        let this_ty = self.this_local.map(|l| self.local_ty(l));
        let mut params: Vec<ValType> = this_ty.into_iter().collect();
        params.extend(captured.iter().map(|c| c.2));
        params.extend(boxes.iter().map(|b| ref_null(self.g.types.arr(b.0))));
        let mut results = vec![ValType::I32];
        if let Some(rt) = self.ret {
            results.push(rt);
        }
        results.extend(outs.iter().map(|c| c.2));
        let n = self.g.outlined.len() as u32;
        self.g.outlined.push(None);
        self.g.helper(Helper::Outlined(n));
        let cap_keys: Vec<LKey> = captured.iter().map(|c| c.0).collect();
        let out_keys: Vec<LKey> = outs.iter().map(|c| c.0).collect();
        let box_keys: Vec<(ArrKind, Vec<LKey>)> = boxes
            .iter()
            .map(|(k, cs)| (*k, cs.iter().map(|c| c.0).collect()))
            .collect();
        let sub = FnGen::new(&mut *self.g, self.class, self.m, params.clone(), self.ret);
        let (body, exits) =
            sub.compile_outlined(try_body, this_ty.is_some(), &cap_keys, &out_keys, &box_keys);
        self.g.outlined[n as usize] = Some((params.clone(), results.clone(), body));
        let suspends = self.g.stmts_may_suspend(try_body);
        let owner = self.name();
        self.g.tries.push((n, suspends, owner));
        let tramp = self
            .g
            .import_fn("glue", &format!("try:{n}"), &params, &results);

        let t_exit = self.new_local(ValType::I32);
        self.code.extend([I::I32Const(0), I::LocalSet(t_exit)]);
        let t_ret = self.ret.map(|t| self.new_local(t));
        let this_local = self.this_local;
        // a body that may suspend runs on a stack of its own and is waited for, which suspends
        // this one even when the body did not: other threads run meanwhile and set the current
        // fiber, so this thread's is kept here and set again once the call is back
        let fiber = if suspends {
            let get = self.g.import_fn("glue", "fiber_get", &[], &[ValType::F64]);
            let set = self.g.import_fn("glue", "fiber_set", &[ValType::F64], &[]);
            Some((self.new_local(ValType::F64), get, set))
        } else {
            None
        };
        // the boxes, holding the values on entry; on a throw the catch path takes them back
        let mut box_locals: Vec<u32> = Vec::new();
        let mut restore: Vec<(u32, u32, i32, ArrKind, ValType)> = Vec::new();
        for (kind, cs) in &boxes {
            let at = self.g.types.arr(*kind);
            for c in cs {
                self.code.push(I::LocalGet(c.1));
                if *kind == ArrKind::Any {
                    self.coerce(Ty::Val(c.2), anyref());
                }
            }
            self.code.push(I::ArrayNewFixed {
                array_type_index: at,
                array_size: cs.len() as u32,
            });
            let b = self.new_local(ref_null(at));
            self.code.push(I::LocalSet(b));
            box_locals.push(b);
            for (j, c) in cs.iter().enumerate() {
                restore.push((c.1, b, j as i32, *kind, c.2));
            }
        }
        self.try_catch_restoring(catches, &restore, |s| {
            if let Some((l, get, _)) = fiber {
                s.code.extend([I::Call(get), I::LocalSet(l)]);
            }
            if let Some(l) = this_local {
                s.code.push(I::LocalGet(l));
            }
            for c in &captured {
                s.code.push(I::LocalGet(c.1));
            }
            for b in &box_locals {
                s.code.push(I::LocalGet(*b));
            }
            s.code.push(I::Call(tramp));
            if let Some((l, _, set)) = fiber {
                s.code.extend([I::LocalGet(l), I::Call(set)]);
            }
            for c in outs.iter().rev() {
                s.code.push(I::LocalSet(c.1));
            }
            if let Some(t) = t_ret {
                s.code.push(I::LocalSet(t));
            }
            s.code.push(I::LocalSet(t_exit));
        });
        let returns = {
            let mut r = false;
            walk_returns(try_body, &mut r);
            r
        };
        if returns {
            self.code
                .extend([I::LocalGet(t_exit), I::I32Const(1), I::I32Eq]);
            self.open(
                I::If(BlockType::Empty),
                false,
                false,
                Vec::new(),
                Vec::new(),
            );
            self.return_from(t_ret);
            self.close();
        }
        for (i, e) in exits.iter().enumerate() {
            self.code
                .extend([I::LocalGet(t_exit), I::I32Const(2 + i as i32), I::I32Eq]);
            self.open(
                I::If(BlockType::Empty),
                false,
                false,
                Vec::new(),
                Vec::new(),
            );
            match e {
                Exit::Break(l) => self.jump(false, *l),
                Exit::Continue(l) => self.jump(true, *l),
            }
            self.close();
        }
    }

    /// A try region around `body`, with the catches.
    fn try_catch_with(&mut self, catches: &[StructuredCatch], body: impl FnOnce(&mut Self)) {
        self.try_catch_restoring(catches, &[], body);
    }

    /// A try region around `body`, with the catches. When it throws, each `(local, box, index,
    /// kind, type)` of `restore` first takes its value back from its box (an outlined body's
    /// locals, as the body left them).
    fn try_catch_restoring(
        &mut self,
        catches: &[StructuredCatch],
        restore: &[(u32, u32, i32, ArrKind, ValType)],
        body: impl FnOnce(&mut Self),
    ) {
        let done = self.open(
            I::Block(BlockType::Empty),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        let externref = ValType::Ref(RefType::EXTERNREF);
        let h = self.open(
            I::Block(BlockType::Result(externref)),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        let label = self.depth(h);
        self.open(
            I::TryTable(
                BlockType::Empty,
                Cow::Owned(vec![Catch::One { tag: 0, label }]),
            ),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        body(self);
        self.close();
        self.code.push(I::Br(self.depth(done)));
        self.close();
        // the caught JS value, as anyref
        self.code.push(I::AnyConvertExtern);
        let ex = self.new_local(anyref());
        self.code.push(I::LocalSet(ex));
        for &(l, b, j, kind, t) in restore {
            let at = self.g.types.arr(kind);
            self.code
                .extend([I::LocalGet(b), I::I32Const(j), I::ArrayGet(at)]);
            if kind == ArrKind::Any {
                self.coerce(Ty::Val(anyref()), t);
            }
            self.code.push(I::LocalSet(l));
        }
        // the glue can log what a catch takes (?wasmdebug)
        let caught = self.g.import_fn("glue", "caught", &[anyref()], &[]);
        self.code.push(I::LocalGet(ex));
        self.code.push(I::Call(caught));
        let s0 = self
            .lmap
            .get(&LKey::Stack(StackReg {
                slot: 0,
                bucket: TypeBucket::Ref,
            }))
            .copied();
        let mut caught_all = false;
        for c in catches {
            let all = matches!(
                c.catch_type.as_deref(),
                None | Some("java/lang/Throwable")
                    | Some("java/lang/Exception")
                    | Some(CHECKED_CATCH)
            );
            if !all {
                self.catch_test(ex, c.catch_type.as_deref().unwrap());
                self.open(
                    I::If(BlockType::Empty),
                    false,
                    false,
                    Vec::new(),
                    Vec::new(),
                );
            }
            if let Some(s0) = s0 {
                self.code.push(I::LocalGet(ex));
                let t = self.local_ty(s0);
                self.coerce(Ty::Val(anyref()), t);
                self.code.push(I::LocalSet(s0));
            }
            self.stmts(&c.body);
            self.code.push(I::Br(self.depth(done)));
            if !all {
                self.close();
            } else {
                caught_all = true;
                break;
            }
        }
        if !caught_all {
            self.code.push(I::LocalGet(ex));
            self.code.push(I::ExternConvertAny);
            self.code.push(I::Throw(0));
        }
        self.close();
    }

    fn catch_test(&mut self, ex: u32, ty: &str) {
        if let Some(&s) = self.g.types.structs.get(ty) {
            self.code.push(I::LocalGet(ex));
            self.code.push(I::RefTestNonNull(HeapType::Concrete(s)));
            return;
        }
        // a runtime class: the glue answers
        let f = self.g.import_fn(
            "glue",
            &format!("isInstance:{ty}"),
            &[anyref()],
            &[ValType::I32],
        );
        self.code.extend([I::LocalGet(ex), I::Call(f)]);
    }

    fn ir_stmt(&mut self, s: &IrStmt) {
        match s {
            IrStmt::AssignLocal { dst, value } => {
                let t = self.expr(value);
                let i = self.local(LKey::Local(*dst), Some(&value.ty()));
                let lt = self.local_ty(i);
                self.note_site(t, lt, value, &|| "local".into());
                self.coerce(t, lt);
                self.site = None;
                self.code.push(I::LocalSet(i));
            }
            IrStmt::AssignTemp { id, ty, value } => {
                let t = self.expr(value);
                let i = self.local(LKey::Temp(*id), Some(ty));
                let lt = self.local_ty(i);
                self.note_site(t, lt, value, &|| "temp".into());
                self.coerce(t, lt);
                self.site = None;
                self.code.push(I::LocalSet(i));
            }
            IrStmt::AssignStackReg { reg, ty, value } => {
                let t = self.expr(value);
                let i = self.local(LKey::Stack(*reg), Some(ty));
                let lt = self.local_ty(i);
                self.note_site(t, lt, value, &|| "stack slot".into());
                self.coerce(t, lt);
                self.site = None;
                self.code.push(I::LocalSet(i));
            }
            IrStmt::ArrayStore {
                elem,
                array,
                index,
                value,
            } => {
                let k = arr_kind(elem);
                let at = self.g.types.arr(k);
                self.value(array, ref_null(at));
                self.value(index, ValType::I32);
                let sv = self.g.types.storage_val(k);
                self.value_to(value, sv, &|| format!("{} array element", kind_name(k)));
                if self.explicit() {
                    let ta = self.scratch(ref_null(at), 0);
                    let ti = self.scratch(ValType::I32, 0);
                    let tv = self.scratch(sv, 1);
                    self.code
                        .extend([I::LocalSet(tv), I::LocalSet(ti), I::LocalSet(ta)]);
                    self.check_index(ta, ti);
                    self.code.extend([
                        I::LocalGet(ta),
                        I::LocalGet(ti),
                        I::LocalGet(tv),
                        I::ArraySet(at),
                    ]);
                } else {
                    self.code.push(I::ArraySet(at));
                }
            }
            IrStmt::PutStatic { field, value } => {
                let (g, vt) = self.g.static_global(field);
                self.value_to(value, vt, &|| {
                    format!("static {}.{}", field.owner, field.name)
                });
                self.code.push(I::GlobalSet(g));
            }
            IrStmt::PutField {
                field,
                receiver,
                value,
            } => {
                let Some((decl, idx, vt)) = self.instance_field(field) else {
                    self.unsupported(
                        format!("field {}.{}", field.owner, field.name),
                        &[receiver, value],
                    );
                    return;
                };
                self.receiver(receiver, &decl);
                self.value_to(value, vt, &|| {
                    format!("field {}.{}", field.owner, field.name)
                });
                let s = self.g.types.structs[&decl];
                self.code.push(I::StructSet {
                    struct_type_index: s,
                    field_index: idx,
                });
            }
            IrStmt::Expr(e) => {
                let t = self.expr(e);
                self.drop_value(t);
            }
            IrStmt::MonitorEnter(e) | IrStmt::MonitorExit(e) => {
                let t = self.expr(e);
                self.drop_value(t);
            }
        }
    }

    fn unsupported(&mut self, what: String, operands: &[&IrExpr]) -> Ty {
        for e in operands {
            let t = self.expr(e);
            self.drop_value(t);
        }
        self.code.push(I::Unreachable);
        self.g.warn(format!("unsupported {what} (traps if run)"));
        Ty::Never
    }

    /// A call whose receiver can only be null (no class that has the method can be
    /// instantiated, e.g. 742's abstract `MixerController`): Java evaluates the receiver and
    /// the arguments, then throws a NullPointerException.
    fn null_receiver(&mut self, receiver: &IrExpr, args: &[IrExpr]) -> Ty {
        self.value(receiver, anyref());
        for a in args {
            let t = self.expr(a);
            self.drop_value(t);
        }
        if self.explicit() {
            self.code.push(I::Drop);
            let npe = self.g.throw_call(THROW_NPE);
            self.code.push(I::Call(npe));
        } else {
            // a null dereference trap, which the try trampolines map to a NullPointerException
            self.code.push(I::RefAsNonNull);
            self.code.push(I::Drop);
        }
        self.code.push(I::Unreachable);
        Ty::Never
    }

    fn instance_field(&self, field: &MemberRef) -> Option<(String, u32, ValType)> {
        let (dc, _) = self
            .g
            .prog
            .resolve_field(&field.owner, &field.name, &field.descriptor)?;
        let fields = self.g.types.fields.get(dc)?;
        let pos = fields
            .iter()
            .position(|(n, d, _)| *n == field.name && *d == field.descriptor)?;
        Some((dc.to_owned(), 1 + pos as u32, fields[pos].2))
    }

    /// Pushes a receiver as `(ref null $class)`, with an explicit null check when asked for.
    fn receiver(&mut self, e: &IrExpr, class: &str) {
        let target = ref_null(self.g.types.structs[class]);
        if self.explicit() && !is_trivially_nonnull(e) {
            let nn = ref_nn(self.g.types.structs[class]);
            self.open(
                I::Block(BlockType::Result(nn)),
                false,
                false,
                Vec::new(),
                Vec::new(),
            );
            self.value(e, target);
            self.code.push(I::BrOnNonNull(0));
            let npe = self.g.throw_call(THROW_NPE);
            self.code.push(I::Call(npe));
            self.code.push(I::Unreachable);
            self.close();
        } else {
            self.value(e, target);
        }
    }

    // ---- conditions ----

    fn cond(&mut self, c: &IrCondition) {
        match c {
            IrCondition::IntCmp { op, lhs, rhs } => {
                if let (
                    IrExpr::BinOp {
                        op: bop,
                        lhs: a,
                        rhs: b,
                        ..
                    },
                    IrExpr::IntConst(0),
                ) = (lhs, rhs)
                {
                    match bop {
                        BinOp::LCmp => {
                            self.value(a, ValType::I64);
                            self.value(b, ValType::I64);
                            self.code.push(match op {
                                CmpOp::Eq => I::I64Eq,
                                CmpOp::Ne => I::I64Ne,
                                CmpOp::Lt => I::I64LtS,
                                CmpOp::Ge => I::I64GeS,
                                CmpOp::Gt => I::I64GtS,
                                CmpOp::Le => I::I64LeS,
                            });
                            return;
                        }
                        BinOp::FCmpL | BinOp::FCmpG | BinOp::DCmpL | BinOp::DCmpG => {
                            let f = matches!(bop, BinOp::FCmpL | BinOp::FCmpG);
                            let g = matches!(bop, BinOp::FCmpG | BinOp::DCmpG);
                            let vt = if f { ValType::F32 } else { ValType::F64 };
                            self.value(a, vt);
                            self.value(b, vt);
                            // NaN makes cmpl -1 and cmpg 1; wasm comparisons are false on NaN
                            let (ins, negate) = match (op, g) {
                                (CmpOp::Eq, _) => (if f { I::F32Eq } else { I::F64Eq }, false),
                                (CmpOp::Ne, _) => (if f { I::F32Ne } else { I::F64Ne }, false),
                                (CmpOp::Lt, false) => (if f { I::F32Ge } else { I::F64Ge }, true),
                                (CmpOp::Le, false) => (if f { I::F32Gt } else { I::F64Gt }, true),
                                (CmpOp::Gt, false) => (if f { I::F32Gt } else { I::F64Gt }, false),
                                (CmpOp::Ge, false) => (if f { I::F32Ge } else { I::F64Ge }, false),
                                (CmpOp::Gt, true) => (if f { I::F32Le } else { I::F64Le }, true),
                                (CmpOp::Ge, true) => (if f { I::F32Lt } else { I::F64Lt }, true),
                                (CmpOp::Lt, true) => (if f { I::F32Lt } else { I::F64Lt }, false),
                                (CmpOp::Le, true) => (if f { I::F32Le } else { I::F64Le }, false),
                            };
                            self.code.push(ins);
                            if negate {
                                self.code.push(I::I32Eqz);
                            }
                            return;
                        }
                        _ => {}
                    }
                }
                let t = self.expr(lhs);
                let vt = match t {
                    Ty::Val(v) => v,
                    _ => ValType::I32,
                };
                self.coerce(t, vt);
                self.value(rhs, vt);
                let ins = match (vt, op) {
                    (ValType::I64, CmpOp::Eq) => I::I64Eq,
                    (ValType::I64, CmpOp::Ne) => I::I64Ne,
                    (ValType::I64, CmpOp::Lt) => I::I64LtS,
                    (ValType::I64, CmpOp::Ge) => I::I64GeS,
                    (ValType::I64, CmpOp::Gt) => I::I64GtS,
                    (ValType::I64, CmpOp::Le) => I::I64LeS,
                    (ValType::F32, CmpOp::Eq) => I::F32Eq,
                    (ValType::F32, CmpOp::Ne) => I::F32Ne,
                    (ValType::F32, CmpOp::Lt) => I::F32Lt,
                    (ValType::F32, CmpOp::Ge) => I::F32Ge,
                    (ValType::F32, CmpOp::Gt) => I::F32Gt,
                    (ValType::F32, CmpOp::Le) => I::F32Le,
                    (ValType::F64, CmpOp::Eq) => I::F64Eq,
                    (ValType::F64, CmpOp::Ne) => I::F64Ne,
                    (ValType::F64, CmpOp::Lt) => I::F64Lt,
                    (ValType::F64, CmpOp::Ge) => I::F64Ge,
                    (ValType::F64, CmpOp::Gt) => I::F64Gt,
                    (ValType::F64, CmpOp::Le) => I::F64Le,
                    (_, CmpOp::Eq) => I::I32Eq,
                    (_, CmpOp::Ne) => I::I32Ne,
                    (_, CmpOp::Lt) => I::I32LtS,
                    (_, CmpOp::Ge) => I::I32GeS,
                    (_, CmpOp::Gt) => I::I32GtS,
                    (_, CmpOp::Le) => I::I32LeS,
                };
                self.code.push(ins);
            }
            IrCondition::RefCmp { eq, lhs, rhs } => {
                let eqref = ValType::Ref(RefType {
                    nullable: true,
                    heap_type: abs_heap(AbstractHeapType::Eq),
                });
                if matches!(rhs, IrExpr::Null) || matches!(lhs, IrExpr::Null) {
                    let e = if matches!(rhs, IrExpr::Null) {
                        lhs
                    } else {
                        rhs
                    };
                    let t = self.expr(e);
                    if let Ty::Val(ValType::Ref(_)) = t {
                        self.code.push(I::RefIsNull);
                    } else {
                        self.drop_value(t);
                        self.code.push(I::I32Const(1));
                    }
                } else {
                    // wasm objects compare with ref.eq; a JS value (a runtime object as anyref)
                    // is not an eqref, so a side that may hold one goes through $helper:RefEq
                    let is_eq = |t: &Ty| match t {
                        Ty::Val(ValType::Ref(r)) => match r.heap_type {
                            HeapType::Concrete(_) => true,
                            HeapType::Abstract { ty, .. } => matches!(
                                ty,
                                AbstractHeapType::Eq
                                    | AbstractHeapType::Struct
                                    | AbstractHeapType::Array
                                    | AbstractHeapType::I31
                                    | AbstractHeapType::None
                            ),
                            _ => false,
                        },
                        _ => false,
                    };
                    let lt = self.expr(lhs);
                    let l_eq = is_eq(&lt);
                    self.note_site(lt, anyref(), lhs, &|| "== operand".into());
                    self.coerce(lt, if l_eq { eqref } else { anyref() });
                    self.site = None;
                    let rt = self.expr(rhs);
                    if l_eq && is_eq(&rt) {
                        self.coerce(rt, eqref);
                        self.code.push(I::RefEq);
                    } else {
                        self.note_site(rt, anyref(), rhs, &|| "== operand".into());
                        self.coerce(rt, anyref());
                        self.site = None;
                        let f = self.g.helper(Helper::RefEq);
                        self.code.push(I::Call(f));
                    }
                }
                if !eq {
                    self.code.push(I::I32Eqz);
                }
            }
            IrCondition::IsNull { is_null, expr } => {
                let t = self.expr(expr);
                match t {
                    Ty::Val(ValType::Ref(_)) | Ty::Never => self.code.push(I::RefIsNull),
                    _ => panic!("{}: null test of a non-reference", self.name()),
                }
                if !is_null {
                    self.code.push(I::I32Eqz);
                }
            }
            IrCondition::And(a, b) => {
                self.cond(a);
                self.open(
                    I::If(BlockType::Result(ValType::I32)),
                    false,
                    false,
                    Vec::new(),
                    Vec::new(),
                );
                self.cond(b);
                self.code.push(I::Else);
                self.code.push(I::I32Const(0));
                self.close();
            }
            IrCondition::Or(a, b) => {
                self.cond(a);
                self.open(
                    I::If(BlockType::Result(ValType::I32)),
                    false,
                    false,
                    Vec::new(),
                    Vec::new(),
                );
                self.code.push(I::I32Const(1));
                self.code.push(I::Else);
                self.cond(b);
                self.close();
            }
        }
    }

    // ---- expressions ----

    fn expr(&mut self, e: &IrExpr) -> Ty {
        match e {
            IrExpr::Null => {
                self.code.push(I::RefNull(abs_heap(AbstractHeapType::None)));
                Ty::Val(ValType::Ref(nullref()))
            }
            IrExpr::IntConst(v) => {
                self.code.push(I::I32Const(*v));
                Ty::Val(ValType::I32)
            }
            IrExpr::LongConst(v) => {
                self.code.push(I::I64Const(*v));
                Ty::Val(ValType::I64)
            }
            IrExpr::FloatConst(v) => {
                self.code.push(I::F32Const((*v).into()));
                Ty::Val(ValType::F32)
            }
            IrExpr::DoubleConst(v) => {
                self.code.push(I::F64Const((*v).into()));
                Ty::Val(ValType::F64)
            }
            IrExpr::StringConst(s) => {
                let g = self.g.literal(s);
                self.code.push(I::GlobalGet(g));
                Ty::Val(anyref())
            }
            IrExpr::ClassConst(_) => {
                self.g.warn("class constant as null".to_owned());
                self.code.push(I::RefNull(abs_heap(AbstractHeapType::None)));
                Ty::Val(ValType::Ref(nullref()))
            }
            IrExpr::This(_) => {
                let l = self.this_local.expect("`this` in a static method");
                self.code.push(I::LocalGet(l));
                Ty::Val(self.local_ty(l))
            }
            IrExpr::Local(lv, t) => {
                let i = self.local(LKey::Local(*lv), Some(t));
                self.code.push(I::LocalGet(i));
                Ty::Val(self.local_ty(i))
            }
            IrExpr::Temp(id, t) => {
                let i = self.local(LKey::Temp(*id), Some(t));
                self.code.push(I::LocalGet(i));
                Ty::Val(self.local_ty(i))
            }
            IrExpr::StackReg(r, t) => {
                let i = self.local(LKey::Stack(*r), Some(t));
                self.code.push(I::LocalGet(i));
                Ty::Val(self.local_ty(i))
            }
            IrExpr::BinOp { op, lhs, rhs, .. } => self.binop(*op, lhs, rhs),
            IrExpr::UnOp { op, operand, .. } => self.unop(*op, operand),
            IrExpr::ArrayLoad { elem, array, index } => {
                let k = arr_kind(elem);
                let at = self.g.types.arr(k);
                self.value(array, ref_null(at));
                self.value(index, ValType::I32);
                if self.explicit() {
                    let ta = self.scratch(ref_null(at), 0);
                    let ti = self.scratch(ValType::I32, 0);
                    self.code.push(I::LocalSet(ti));
                    self.code.push(I::LocalSet(ta));
                    self.check_index(ta, ti);
                    self.code.extend([I::LocalGet(ta), I::LocalGet(ti)]);
                }
                self.code.push(array_get(k, at));
                let ev = self.g.types.elem_val(elem);
                if k == ArrKind::Any {
                    self.coerce(Ty::Val(anyref()), ev);
                }
                Ty::Val(ev)
            }
            IrExpr::ArrayLength(a) => {
                let arrayref = ValType::Ref(RefType {
                    nullable: true,
                    heap_type: abs_heap(AbstractHeapType::Array),
                });
                self.value(a, arrayref);
                if self.explicit() {
                    let ta = self.scratch(arrayref, 0);
                    self.code.push(I::LocalSet(ta));
                    self.check_null(ta);
                    self.code.extend([I::LocalGet(ta), I::ArrayLen]);
                } else {
                    self.code.push(I::ArrayLen);
                }
                Ty::Val(ValType::I32)
            }
            IrExpr::GetStatic { field, .. } => {
                let (g, vt) = self.g.static_global(field);
                self.code.push(I::GlobalGet(g));
                Ty::Val(vt)
            }
            IrExpr::GetField {
                field, receiver, ..
            } => {
                let Some((decl, idx, vt)) = self.instance_field(field) else {
                    return self
                        .unsupported(format!("field {}.{}", field.owner, field.name), &[receiver]);
                };
                self.receiver(receiver, &decl);
                let s = self.g.types.structs[&decl];
                self.code.push(I::StructGet {
                    struct_type_index: s,
                    field_index: idx,
                });
                Ty::Val(vt)
            }
            IrExpr::Invoke {
                kind,
                method,
                receiver,
                args,
                ..
            } => self.invoke(*kind, method, receiver.as_deref(), args),
            IrExpr::Alloc(class) => {
                if !self.g.prog.is_object_class(class) {
                    return self.unsupported(format!("allocation of {class}"), &[]);
                }
                let f = self.g.helper(Helper::New(class.clone()));
                self.code.push(I::Call(f));
                Ty::Val(ref_nn(self.g.types.structs[class]))
            }
            IrExpr::NewExternal {
                class,
                ctor_desc,
                args,
            } => self.new_external(class, ctor_desc, args),
            IrExpr::NewObject {
                class,
                ctor_desc,
                args,
            } => {
                if !self.g.prog.is_object_class(class) {
                    return self.new_external(class, ctor_desc, args);
                }
                let Some(ctor) = self.g.func_index(&key(class, "<init>", ctor_desc)) else {
                    let refs: Vec<&IrExpr> = args.iter().collect();
                    return self
                        .unsupported(format!("constructor {class}.<init>{ctor_desc}"), &refs);
                };
                let new = self.g.helper(Helper::New(class.clone()));
                let vt = ref_null(self.g.types.structs[class]);
                let tmp = self.new_local(vt);
                self.code.push(I::Call(new));
                self.code.push(I::LocalSet(tmp));
                self.code.push(I::LocalGet(tmp));
                let m = self.g.prog.method(class, "<init>", ctor_desc).unwrap();
                let (params, _) = self.g.sig(class, m);
                for (a, p) in args.iter().zip(params.iter().skip(1)) {
                    self.value(a, *p);
                }
                self.code.push(I::Call(ctor));
                self.code.push(I::LocalGet(tmp));
                Ty::Val(vt)
            }
            IrExpr::NewArray { elem, length } => {
                let at = self.g.types.arr(arr_kind(elem));
                self.value(length, ValType::I32);
                self.code.push(I::ArrayNewDefault(at));
                Ty::Val(ref_nn(at))
            }
            IrExpr::ArrayInit { elem, elements } => {
                let k = arr_kind(elem);
                let at = self.g.types.arr(k);
                let sv = self.g.types.storage_val(k);
                for el in elements {
                    self.value(el, sv);
                }
                self.code.push(I::ArrayNewFixed {
                    array_type_index: at,
                    array_size: elements.len() as u32,
                });
                Ty::Val(ref_nn(at))
            }
            IrExpr::MultiANewArray { elem, dims } => {
                for d in dims {
                    self.value(d, ValType::I32);
                }
                let f = self
                    .g
                    .helper(Helper::Multi(elem.clone(), dims.len() as u32));
                self.code.push(I::Call(f));
                Ty::Val(ref_null(self.g.types.arr(arr_kind(elem))))
            }
            IrExpr::CheckCast { expr, target } => {
                let t = self.expr(expr);
                // (String) and a cast to one of the client's interfaces: tested here, a
                // ClassCastException if the value is neither null nor one (a cast to a runtime
                // class or interface is the front end's `cast` import, which tests and throws)
                if let IrType::Ref(c) = target {
                    let is_iface = self.g.prog.class(c).is_some_and(|k| k.is_interface());
                    if c == "java/lang/String" || is_iface {
                        let l = self.new_local(anyref());
                        self.coerce(t, anyref());
                        self.code.push(I::LocalSet(l));
                        self.code.push(I::Block(BlockType::Empty));
                        self.code.extend([I::LocalGet(l), I::RefIsNull, I::BrIf(0)]);
                        if is_iface {
                            self.iface_test(l, c);
                        } else {
                            let ext = ValType::Ref(RefType::EXTERNREF);
                            let test = self.g.import_builtin(
                                "wasm:js-string",
                                "test",
                                &[ext],
                                &[ValType::I32],
                            );
                            self.code
                                .extend([I::LocalGet(l), I::ExternConvertAny, I::Call(test)]);
                        }
                        self.code.push(I::BrIf(0));
                        let cce = self.g.throw_call(THROW_CCE);
                        self.code
                            .extend([I::Call(cce), I::Unreachable, I::End, I::LocalGet(l)]);
                        return Ty::Val(anyref());
                    }
                }
                let external = matches!(target, IrType::Ref(c) if !self.g.prog.is_object_class(c));
                if external {
                    return t;
                }
                let vt = self.g.types.val_of_ir(target);
                self.coerce(t, vt);
                Ty::Val(vt)
            }
            IrExpr::InstanceOf { expr, target } => {
                let t = self.expr(expr);
                let heap = match target {
                    IrType::Ref(c) if self.g.prog.is_object_class(c) => {
                        Some(HeapType::Concrete(self.g.types.structs[c]))
                    }
                    IrType::Array(elem) => {
                        Some(HeapType::Concrete(self.g.types.arr(arr_kind(elem))))
                    }
                    IrType::Ref(c) if c == "java/lang/Object" => None,
                    IrType::Ref(c) if self.g.prog.class(c).is_some_and(|k| k.is_interface()) => {
                        let l = self.new_local(anyref());
                        self.coerce(t, anyref());
                        self.code.push(I::LocalSet(l));
                        self.iface_test(l, c);
                        return Ty::Val(ValType::I32);
                    }
                    _ => {
                        self.drop_value(t);
                        self.code.push(I::I32Const(0));
                        self.g
                            .warn(format!("instanceof {target:?} is always false"));
                        return Ty::Val(ValType::I32);
                    }
                };
                self.coerce(t, anyref());
                match heap {
                    Some(h) => self.code.push(I::RefTestNonNull(h)),
                    None => {
                        self.code.push(I::RefIsNull);
                        self.code.push(I::I32Eqz);
                    }
                }
                Ty::Val(ValType::I32)
            }
            IrExpr::StringConcat(parts) => {
                // JS string concatenation in the glue: `str_of(a)` for one part, `concat(a, b)`
                // folded left for more (each part is a string or an object; the front end turned
                // numbers into strings)
                let any = anyref();
                if parts.len() == 1 {
                    self.value(&parts[0], any);
                    let f = self.g.import_fn("glue", "str_of", &[any], &[any]);
                    self.code.push(I::Call(f));
                    return Ty::Val(any);
                }
                let f = self.g.import_fn("glue", "concat", &[any, any], &[any]);
                for (i, p) in parts.iter().enumerate() {
                    self.value(p, any);
                    if i > 0 {
                        self.code.push(I::Call(f));
                    }
                }
                Ty::Val(any)
            }
            IrExpr::PostIncField {
                receiver,
                field,
                delta,
            } => {
                let Some((decl, idx, _)) = self.instance_field(field) else {
                    return self
                        .unsupported(format!("field {}.{}", field.owner, field.name), &[receiver]);
                };
                let s = self.g.types.structs[&decl];
                self.receiver(receiver, &decl);
                let r = self.new_local(ref_null(s));
                let old = self.new_local(ValType::I32);
                self.code.extend([
                    I::LocalSet(r),
                    I::LocalGet(r),
                    I::StructGet {
                        struct_type_index: s,
                        field_index: idx,
                    },
                    I::LocalSet(old),
                    I::LocalGet(r),
                    I::LocalGet(old),
                    I::I32Const(*delta),
                    I::I32Add,
                    I::StructSet {
                        struct_type_index: s,
                        field_index: idx,
                    },
                    I::LocalGet(old),
                ]);
                Ty::Val(ValType::I32)
            }
            IrExpr::PostIncStatic { field, delta } => {
                let (g, _) = self.g.static_global(field);
                let old = self.new_local(ValType::I32);
                self.code.extend([
                    I::GlobalGet(g),
                    I::LocalTee(old),
                    I::I32Const(*delta),
                    I::I32Add,
                    I::GlobalSet(g),
                    I::LocalGet(old),
                ]);
                Ty::Val(ValType::I32)
            }
            IrExpr::PostIncLocal { var, delta } => {
                let i = self.local(LKey::Local(*var), Some(&IrType::Int));
                self.code.extend([
                    I::LocalGet(i),
                    I::LocalGet(i),
                    I::I32Const(*delta),
                    I::I32Add,
                    I::LocalSet(i),
                ]);
                Ty::Val(ValType::I32)
            }
            IrExpr::Ternary {
                cond,
                then_expr,
                else_expr,
                ty,
            } => {
                let vt = match ty {
                    IrType::Ref(_) | IrType::Array(_) | IrType::Null => {
                        let a = then_expr.ty();
                        let b = else_expr.ty();
                        self.common_ref(&[a, b, ty.clone()])
                    }
                    t => self.g.types.val_of_ir(t),
                };
                self.cond(cond);
                self.open(
                    I::If(BlockType::Result(vt)),
                    false,
                    false,
                    Vec::new(),
                    Vec::new(),
                );
                self.value(then_expr, vt);
                self.code.push(I::Else);
                self.value(else_expr, vt);
                self.close();
                Ty::Val(vt)
            }
        }
    }

    /// `new` of a runtime class: an import named by the front end's key (`ctor_desc`).
    fn new_external(&mut self, class: &str, key: &str, args: &[IrExpr]) -> Ty {
        let Some(ext) = self.g.external(key).cloned() else {
            let refs: Vec<&IrExpr> = args.iter().collect();
            return self.unsupported(format!("new {class}"), &refs);
        };
        let descriptor = format!("({}){}", ext.params.join(""), ext.ret);
        self.ext_import(InvokeKind::Static, key, &descriptor, None, args)
    }

    fn binop(&mut self, op: BinOp, lhs: &IrExpr, rhs: &IrExpr) -> Ty {
        use BinOp::*;
        let int = |s: &mut Self, ins: I<'static>| {
            s.value(lhs, ValType::I32);
            s.value(rhs, ValType::I32);
            s.code.push(ins);
            Ty::Val(ValType::I32)
        };
        let long = |s: &mut Self, ins: I<'static>| {
            s.value(lhs, ValType::I64);
            s.value(rhs, ValType::I64);
            s.code.push(ins);
            Ty::Val(ValType::I64)
        };
        let lshift = |s: &mut Self, ins: I<'static>| {
            s.value(lhs, ValType::I64);
            s.value(rhs, ValType::I32);
            s.code.push(I::I64ExtendI32U);
            s.code.push(ins);
            Ty::Val(ValType::I64)
        };
        let fl = |s: &mut Self, ins: I<'static>| {
            s.value(lhs, ValType::F32);
            s.value(rhs, ValType::F32);
            s.code.push(ins);
            Ty::Val(ValType::F32)
        };
        let db = |s: &mut Self, ins: I<'static>| {
            s.value(lhs, ValType::F64);
            s.value(rhs, ValType::F64);
            s.code.push(ins);
            Ty::Val(ValType::F64)
        };
        let helper = |s: &mut Self, h: Helper, vt: ValType, rt: ValType| {
            s.value(lhs, vt);
            s.value(rhs, vt);
            let f = s.g.helper(h);
            s.code.push(I::Call(f));
            Ty::Val(rt)
        };
        match op {
            IAdd => int(self, I::I32Add),
            ISub => int(self, I::I32Sub),
            IMul => int(self, I::I32Mul),
            IAnd => int(self, I::I32And),
            IOr => int(self, I::I32Or),
            IXor => int(self, I::I32Xor),
            IShl => int(self, I::I32Shl),
            IShr => int(self, I::I32ShrS),
            IUShr => int(self, I::I32ShrU),
            IDiv => self.divide(lhs, rhs, false, false),
            IRem => self.divide(lhs, rhs, false, true),
            LAdd => long(self, I::I64Add),
            LSub => long(self, I::I64Sub),
            LMul => long(self, I::I64Mul),
            LAnd => long(self, I::I64And),
            LOr => long(self, I::I64Or),
            LXor => long(self, I::I64Xor),
            LShl => lshift(self, I::I64Shl),
            LShr => lshift(self, I::I64ShrS),
            LUShr => lshift(self, I::I64ShrU),
            LDiv => self.divide(lhs, rhs, true, false),
            LRem => self.divide(lhs, rhs, true, true),
            FAdd => fl(self, I::F32Add),
            FSub => fl(self, I::F32Sub),
            FMul => fl(self, I::F32Mul),
            FDiv => fl(self, I::F32Div),
            DAdd => db(self, I::F64Add),
            DSub => db(self, I::F64Sub),
            DMul => db(self, I::F64Mul),
            DDiv => db(self, I::F64Div),
            FRem => {
                self.value(lhs, ValType::F64);
                self.value(rhs, ValType::F64);
                let f = self.g.import_fn(
                    "glue",
                    "fmod",
                    &[ValType::F64, ValType::F64],
                    &[ValType::F64],
                );
                self.code.push(I::Call(f));
                self.code.push(I::F32DemoteF64);
                Ty::Val(ValType::F32)
            }
            DRem => {
                self.value(lhs, ValType::F64);
                self.value(rhs, ValType::F64);
                let f = self.g.import_fn(
                    "glue",
                    "fmod",
                    &[ValType::F64, ValType::F64],
                    &[ValType::F64],
                );
                self.code.push(I::Call(f));
                Ty::Val(ValType::F64)
            }
            LCmp => helper(self, Helper::LCmp, ValType::I64, ValType::I32),
            FCmpL => helper(self, Helper::FCmp(false), ValType::F32, ValType::I32),
            FCmpG => helper(self, Helper::FCmp(true), ValType::F32, ValType::I32),
            DCmpL => helper(self, Helper::DCmp(false), ValType::F64, ValType::I32),
            DCmpG => helper(self, Helper::DCmp(true), ValType::F64, ValType::I32),
        }
    }

    fn unop(&mut self, op: UnOp, x: &IrExpr) -> Ty {
        use UnOp::*;
        let (from, ins, to): (ValType, Vec<I<'static>>, ValType) = match op {
            INeg => {
                self.code.push(I::I32Const(0));
                (ValType::I32, vec![I::I32Sub], ValType::I32)
            }
            LNeg => {
                self.code.push(I::I64Const(0));
                (ValType::I64, vec![I::I64Sub], ValType::I64)
            }
            FNeg => (ValType::F32, vec![I::F32Neg], ValType::F32),
            DNeg => (ValType::F64, vec![I::F64Neg], ValType::F64),
            I2L => (ValType::I32, vec![I::I64ExtendI32S], ValType::I64),
            I2F => (ValType::I32, vec![I::F32ConvertI32S], ValType::F32),
            I2D => (ValType::I32, vec![I::F64ConvertI32S], ValType::F64),
            L2I => (ValType::I64, vec![I::I32WrapI64], ValType::I32),
            L2F => (ValType::I64, vec![I::F32ConvertI64S], ValType::F32),
            L2D => (ValType::I64, vec![I::F64ConvertI64S], ValType::F64),
            F2I => (ValType::F32, vec![I::I32TruncSatF32S], ValType::I32),
            F2L => (ValType::F32, vec![I::I64TruncSatF32S], ValType::I64),
            F2D => (ValType::F32, vec![I::F64PromoteF32], ValType::F64),
            D2I => (ValType::F64, vec![I::I32TruncSatF64S], ValType::I32),
            D2L => (ValType::F64, vec![I::I64TruncSatF64S], ValType::I64),
            D2F => (ValType::F64, vec![I::F32DemoteF64], ValType::F32),
            I2B => (ValType::I32, vec![I::I32Extend8S], ValType::I32),
            I2C => (
                ValType::I32,
                vec![I::I32Const(0xffff), I::I32And],
                ValType::I32,
            ),
            I2S => (ValType::I32, vec![I::I32Extend16S], ValType::I32),
        };
        self.value(x, from);
        self.code.extend(ins);
        Ty::Val(to)
    }

    /// Throws a NullPointerException if the local is null (inline, no call on the fast path).
    fn check_null(&mut self, ta: u32) {
        self.code.extend([I::LocalGet(ta), I::RefIsNull]);
        self.open(
            I::If(BlockType::Empty),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        let npe = self.g.throw_call(THROW_NPE);
        self.code.push(I::Call(npe));
        self.close();
    }

    /// Null and bounds checks before an array access, inline.
    fn check_index(&mut self, ta: u32, ti: u32) {
        self.check_null(ta);
        self.code
            .extend([I::LocalGet(ti), I::LocalGet(ta), I::ArrayLen, I::I32GeU]);
        self.open(
            I::If(BlockType::Empty),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        let oob = self.g.throw_call(THROW_AIOOBE);
        self.code.push(I::Call(oob));
        self.close();
    }

    /// Java division: an ArithmeticException on zero (with explicit checks), MIN / -1 = MIN.
    fn divide(&mut self, lhs: &IrExpr, rhs: &IrExpr, long: bool, rem: bool) -> Ty {
        let vt = if long { ValType::I64 } else { ValType::I32 };
        self.value(lhs, vt);
        self.value(rhs, vt);
        let ta = self.scratch(vt, 2);
        let tb = self.scratch(vt, 3);
        self.code.push(I::LocalSet(tb));
        self.code.push(I::LocalSet(ta));
        if self.explicit() {
            self.code
                .extend([I::LocalGet(tb), if long { I::I64Eqz } else { I::I32Eqz }]);
            self.open(
                I::If(BlockType::Empty),
                false,
                false,
                Vec::new(),
                Vec::new(),
            );
            let t = self.g.throw_call(THROW_ARITH);
            self.code.push(I::Call(t));
            self.close();
        }
        if rem {
            // rem_s of MIN by -1 is 0 in wasm, as in Java
            self.code.extend([
                I::LocalGet(ta),
                I::LocalGet(tb),
                if long { I::I64RemS } else { I::I32RemS },
            ]);
            return Ty::Val(vt);
        }
        self.code.extend([
            I::LocalGet(tb),
            if long {
                I::I64Const(-1)
            } else {
                I::I32Const(-1)
            },
            if long { I::I64Eq } else { I::I32Eq },
        ]);
        self.open(
            I::If(BlockType::Result(vt)),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        self.code.extend([
            if long { I::I64Const(0) } else { I::I32Const(0) },
            I::LocalGet(ta),
            if long { I::I64Sub } else { I::I32Sub },
        ]);
        self.code.push(I::Else);
        self.code.extend([
            I::LocalGet(ta),
            I::LocalGet(tb),
            if long { I::I64DivS } else { I::I32DivS },
        ]);
        self.close();
        Ty::Val(vt)
    }

    /// The current fiber: the env.fiber global, or (0 until the thread's first ask) the id the
    /// runtime's ObjectOps.fiber() gives it.
    fn current_fiber(&mut self) -> Ty {
        let t = self.new_local(ValType::F64);
        let alloc = self.g.import_fn("std", FIBER_KEY, &[], &[ValType::F64]);
        self.code.extend([
            I::GlobalGet(G_FIBER),
            I::LocalTee(t),
            I::F64Const(0f64.into()),
            I::F64Eq,
        ]);
        self.open(
            I::If(BlockType::Result(ValType::F64)),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        self.code.extend([I::Call(alloc), I::Else, I::LocalGet(t)]);
        self.close();
        Ty::Val(ValType::F64)
    }

    /// `$native.*`: an access to native memory (memory 0, the runtime's).
    fn native_memory(&mut self, name: &str, args: &[IrExpr]) -> Ty {
        let arg = |align: u32| MemArg {
            offset: 0,
            align,
            target: MemArgTarget::Memory(NATIVE_MEMORY),
            ordering: None,
        };
        let (i32v, i64v, f32v, f64v) = (ValType::I32, ValType::I64, ValType::F32, ValType::F64);
        // sun.misc.Unsafe: the receiver, null-checked, before the address
        let args = match name {
            "putByte" | "putShort" | "putInt" | "putFloat" | "getInt" => {
                self.value(&args[0], anyref());
                self.code.extend([I::RefAsNonNull, I::Drop]);
                &args[1..]
            }
            _ => args,
        };
        // (instruction, value type it stores, type it loads)
        let (ins, store, load): (I<'static>, Option<ValType>, Option<ValType>) = match name {
            "putByte" | "store_i8" => (I::I32Store8(arg(0)), Some(i32v), None),
            "putShort" | "store_i16" => (I::I32Store16(arg(1)), Some(i32v), None),
            "putInt" | "store_i32" => (I::I32Store(arg(2)), Some(i32v), None),
            "putFloat" | "store_f32" => (I::F32Store(arg(2)), Some(f32v), None),
            "store_i64" => (I::I64Store(arg(3)), Some(i64v), None),
            "store_f64" => (I::F64Store(arg(3)), Some(f64v), None),
            "getInt" | "load_i32" => (I::I32Load(arg(2)), None, Some(i32v)),
            "load_i8" => (I::I32Load8S(arg(0)), None, Some(i32v)),
            "load_u8" => (I::I32Load8U(arg(0)), None, Some(i32v)),
            "load_i16" => (I::I32Load16S(arg(1)), None, Some(i32v)),
            "load_u16" => (I::I32Load16U(arg(1)), None, Some(i32v)),
            "load_i64" => (I::I64Load(arg(3)), None, Some(i64v)),
            "load_f32" => (I::F32Load(arg(2)), None, Some(f32v)),
            "load_f64" => (I::F64Load(arg(3)), None, Some(f64v)),
            "copy_native" => {
                for a in &args[..3] {
                    self.value(a, i32v);
                }
                self.code.push(I::MemoryCopy {
                    src_mem: NATIVE_MEMORY,
                    dst_mem: NATIVE_MEMORY,
                });
                return Ty::Void;
            }
            // the glue's allocator (natives/memory): zeroed blocks
            "alloc_native" => {
                self.value(&args[0], i32v);
                let f = self.g.import_fn("glue", "native_alloc", &[i32v], &[i32v]);
                self.code.push(I::Call(f));
                return Ty::Val(i32v);
            }
            "free_native" => {
                self.value(&args[0], i32v);
                let f = self.g.import_fn("glue", "native_free", &[i32v], &[]);
                self.code.push(I::Call(f));
                return Ty::Void;
            }
            // the module's monitors (tools/wasm/runtime/$monitor.ts): the scheduler's checkpoint, a
            // wait for a monitor or a notify (all may suspend), and waking a waiter
            "monitor_checkpoint" | "monitor_block" | "monitor_release" | "monitor_wait" => {
                let params: Vec<ValType> = match name {
                    "monitor_checkpoint" => vec![f64v],
                    "monitor_wait" => vec![anyref(), i64v, f64v],
                    _ => vec![anyref()],
                };
                for (a, p) in args.iter().zip(&params) {
                    self.value(a, *p);
                }
                let f = self.g.import_fn("glue", name, &params, &[]);
                self.code.push(I::Call(f));
                return Ty::Void;
            }
            "current_fiber" => return self.current_fiber(),
            // the JS heap's pressure (what of the soft references to let go)
            "memory_pressure" => {
                let f = self.g.import_fn("glue", "memory_pressure", &[], &[f64v]);
                self.code.push(I::Call(f));
                return Ty::Val(f64v);
            }
            other => panic!("no native memory access {other}"),
        };
        self.value(&args[0], i32v);
        if let Some(v) = store {
            self.value(&args[1], v);
        }
        self.code.push(ins);
        match load {
            Some(v) => Ty::Val(v),
            None => Ty::Void,
        }
    }

    /// The front end has checked or proved the ranges for get, set and copy.
    fn arr_intrinsic(&mut self, name: &str, descriptor: &str, args: &[IrExpr]) -> Ty {
        let md = parse_method_descriptor(descriptor).expect("$arr descriptor");
        let JFieldType::Array(inner) = &md.params[0] else {
            panic!("$arr on a non-array: {descriptor}");
        };
        let elem = ArrayElemType::from_field_type(inner);
        let k = arr_kind(&elem);
        let at = self.g.types.arr(k);
        if name == "clone" {
            // `$arr.clone([X)[X`: the copy comes back as anyref, cast to the array's type
            let f = self.g.helper(Helper::ArrayClone);
            self.value(&args[0], anyref());
            self.code.push(I::Call(f));
            let rt = ref_null(at);
            self.coerce(Ty::Val(anyref()), rt);
            return Ty::Val(rt);
        }
        self.value(&args[0], ref_null(at));
        self.value(&args[1], ValType::I32);
        if name == "copy" {
            debug_assert_eq!(md.params[0], md.params[2]);
            self.value(&args[2], ref_null(at));
            self.value(&args[3], ValType::I32);
            self.value(&args[4], ValType::I32);
            self.code.push(I::ArrayCopy {
                array_type_index_dst: at,
                array_type_index_src: at,
            });
            return Ty::Void;
        }
        if name == "set" {
            let sv = self.g.types.storage_val(k);
            self.value(&args[2], sv);
            self.code.push(I::ArraySet(at));
            return Ty::Void;
        }
        self.code.push(array_get(k, at));
        let ev = self.g.types.elem_val(&elem);
        if k == ArrKind::Any {
            self.coerce(Ty::Val(anyref()), ev);
        }
        Ty::Val(ev)
    }

    fn args_for(&mut self, args: &[IrExpr], params: &[ValType], callee: &MemberRef) {
        for (i, (a, p)) in args.iter().zip(params).enumerate() {
            self.value_to(a, *p, &|| {
                format!(
                    "arg {i} of {}.{}{}",
                    callee.owner, callee.name, callee.descriptor
                )
            });
        }
    }

    fn invoke(
        &mut self,
        kind: InvokeKind,
        mr: &MemberRef,
        receiver: Option<&IrExpr>,
        args: &[IrExpr],
    ) -> Ty {
        if self.g.prog.class(&mr.owner).is_none() {
            return self.external_call(kind, mr, receiver, args);
        }
        let ret_of = |s: &Self, ret: Option<ValType>| -> Ty {
            let _ = s;
            match ret {
                Some(v) => Ty::Val(v),
                None => Ty::Void,
            }
        };
        let target: Option<MKey> = match kind {
            InvokeKind::Static | InvokeKind::Special => self
                .g
                .prog
                .resolve_method(&mr.owner, &mr.name, &mr.descriptor)
                .map(|(dc, _)| key(dc, &mr.name, &mr.descriptor)),
            InvokeKind::Virtual | InvokeKind::Interface => {
                let impls = self
                    .g
                    .prog
                    .implementations(kind, &mr.owner, &mr.name, &mr.descriptor);
                if impls.len() == 1 {
                    Some(impls[0].clone())
                } else if impls.is_empty() {
                    None
                } else if kind == InvokeKind::Virtual {
                    return self.vcall(mr, receiver.unwrap(), args);
                } else {
                    return self.icall(mr, receiver.unwrap(), args);
                }
            }
        };
        let Some(target) = target else {
            if let Some(r) = receiver
                && matches!(kind, InvokeKind::Virtual | InvokeKind::Interface)
                && !self.g.prog.instantiable(kind, &mr.owner)
            {
                return self.null_receiver(r, args);
            }
            let mut ops: Vec<&IrExpr> = receiver.into_iter().collect();
            ops.extend(args.iter());
            return self.unsupported(
                format!("call {}.{}{}", mr.owner, mr.name, mr.descriptor),
                &ops,
            );
        };
        let Some(f) = self.g.func_index(&target) else {
            let mut ops: Vec<&IrExpr> = receiver.into_iter().collect();
            ops.extend(args.iter());
            return self.unsupported(
                format!("unreached {}.{}{}", target.0, target.1, target.2),
                &ops,
            );
        };
        let m = self.g.prog.method(&target.0, &target.1, &target.2).unwrap();
        let tclass = self
            .g
            .prog
            .classes
            .get_key_value(target.0.as_str())
            .map(|(c, _)| *c)
            .unwrap();
        let (params, ret) = self.g.sig(tclass, m);
        let mut rest = params.as_slice();
        if let Some(r) = receiver.filter(|_| !m.is_static()) {
            let this_class = self.g.this_class(tclass, m);
            if matches!(kind, InvokeKind::Virtual | InvokeKind::Interface) {
                self.receiver(r, this_class);
            } else {
                self.value(r, params[0]);
            }
            rest = &params[1..];
        } else if let Some(r) = receiver {
            let t = self.expr(r);
            self.drop_value(t);
        }
        self.args_for(args, rest, mr);
        self.code.push(I::Call(f));
        ret_of(self, ret)
    }

    /// An interface call with several implementations. Interface values are anyref; per
    /// implementing hierarchy (`Prog::iface_targets`, disjoint) a type test, then that class's call:
    /// direct for one implementation, through its vtable for more. No match: a null receiver
    /// (trapping as a null dereference, the glue's NullPointerException) or a broken program.
    fn icall(&mut self, mr: &MemberRef, receiver: &IrExpr, args: &[IrExpr]) -> Ty {
        let targets = self
            .g
            .prog
            .iface_targets(&mr.owner, &mr.name, &mr.descriptor);
        let (params, ret) = self.g.types.method_sig(None, &mr.descriptor);
        let r = self.new_local(anyref());
        self.value(receiver, anyref());
        self.code.push(I::LocalSet(r));
        let mut arg_locals = Vec::new();
        for (i, (a, p)) in args.iter().zip(&params).enumerate() {
            self.value_to(a, *p, &|| {
                format!("arg {i} of {}.{}{}", mr.owner, mr.name, mr.descriptor)
            });
            let l = self.new_local(*p);
            self.code.push(I::LocalSet(l));
            arg_locals.push(l);
        }
        let bt = match ret {
            Some(v) => BlockType::Result(v),
            None => BlockType::Empty,
        };
        let done = self.open(I::Block(bt), false, false, Vec::new(), Vec::new());
        for (c, impls) in targets {
            let s = self.g.types.structs[c];
            self.code
                .extend([I::LocalGet(r), I::RefTestNonNull(HeapType::Concrete(s))]);
            self.open(
                I::If(BlockType::Empty),
                false,
                false,
                Vec::new(),
                Vec::new(),
            );
            if impls.len() == 1 {
                let target = &impls[0];
                let Some(f) = self.g.func_index(target) else {
                    panic!("{}: unreached implementation {target:?}", self.name());
                };
                let m = self.g.prog.method(&target.0, &target.1, &target.2).unwrap();
                let tclass = self
                    .g
                    .prog
                    .classes
                    .get_key_value(target.0.as_str())
                    .map(|(k, _)| *k)
                    .unwrap();
                let tc = self.g.this_class(tclass, m);
                let ts = self.g.types.structs[tc];
                self.code
                    .extend([I::LocalGet(r), I::RefCastNonNull(HeapType::Concrete(ts))]);
                for l in &arg_locals {
                    self.code.push(I::LocalGet(*l));
                }
                self.code.push(I::Call(f));
            } else {
                let root = self.g.prog.slot_root(c, &mr.name, &mr.descriptor);
                let slot_key = key(root, &mr.name, &mr.descriptor);
                let slots = &self.g.types.slots[c];
                let pos = slots
                    .iter()
                    .position(|(k, _)| *k == slot_key)
                    .unwrap_or_else(|| panic!("no vtable slot {slot_key:?} in {c}"));
                let fty = slots[pos].1;
                let v = self.g.types.vtables[c];
                let rc = self.new_local(ref_nn(s));
                self.code.extend([
                    I::LocalGet(r),
                    I::RefCastNonNull(HeapType::Concrete(s)),
                    I::LocalTee(rc),
                ]);
                for l in &arg_locals {
                    self.code.push(I::LocalGet(*l));
                }
                self.code.extend([
                    I::LocalGet(rc),
                    I::StructGet {
                        struct_type_index: s,
                        field_index: 0,
                    },
                    I::StructGet {
                        struct_type_index: v,
                        field_index: 1 + pos as u32,
                    },
                    I::CallRef(fty),
                ]);
            }
            let d = self.depth(done);
            self.code.push(I::Br(d));
            self.close();
        }
        self.code
            .extend([I::LocalGet(r), I::RefAsNonNull, I::Drop, I::Unreachable]);
        self.close();
        match ret {
            Some(v) => Ty::Val(v),
            None => Ty::Void,
        }
    }

    /// `instanceof` an interface: a type test per implementing hierarchy.
    fn iface_test(&mut self, local: u32, iface: &str) {
        let roots = self.g.prog.iface_roots(iface);
        if roots.is_empty() {
            self.code.push(I::I32Const(0));
            return;
        }
        for (i, c) in roots.iter().enumerate() {
            let s = self.g.types.structs[*c];
            self.code
                .extend([I::LocalGet(local), I::RefTestNonNull(HeapType::Concrete(s))]);
            if i > 0 {
                self.code.push(I::I32Or);
            }
        }
    }

    /// Whether the method being compiled may suspend (an awaited call here or below).
    fn method_may_suspend(&self) -> bool {
        self.g
            .suspending
            .contains(&key(self.class, &self.m.name, &self.m.descriptor))
    }

    fn vcall(&mut self, mr: &MemberRef, receiver: &IrExpr, args: &[IrExpr]) -> Ty {
        let owner = mr.owner.as_str();
        let root = self.g.prog.slot_root(owner, &mr.name, &mr.descriptor);
        let slot_key = key(root, &mr.name, &mr.descriptor);
        let slots = &self.g.types.slots[owner];
        let pos = slots
            .iter()
            .position(|(k, _)| *k == slot_key)
            .unwrap_or_else(|| panic!("no vtable slot {slot_key:?} in {owner}"));
        let fty = slots[pos].1;
        let (params, ret) = self.g.types.method_sig(Some(root), &mr.descriptor);
        let s = self.g.types.structs[owner];
        let v = self.g.types.vtables[owner];
        let r = self.new_local(ref_null(s));
        self.receiver(receiver, owner);
        self.code.push(I::LocalTee(r));
        self.args_for(args, &params[1..], mr);
        self.code.extend([
            I::LocalGet(r),
            I::StructGet {
                struct_type_index: s,
                field_index: 0,
            },
            I::StructGet {
                struct_type_index: v,
                field_index: 1 + pos as u32,
            },
            I::CallRef(fty),
        ]);
        match ret {
            Some(v) => Ty::Val(v),
            None => Ty::Void,
        }
    }

    /// Keep the operand's concrete type. The explicit throw must survive even if the caller
    /// discards the result, and is catchable directly by a Wasm try in either check mode.
    fn require_non_null(&mut self, arg: &IrExpr) -> Ty {
        let block = self.code.len();
        self.open(
            I::Block(BlockType::Empty),
            false,
            false,
            Vec::new(),
            Vec::new(),
        );
        let result = match self.expr(arg) {
            Ty::Val(ValType::Ref(r)) if r.nullable => {
                let npe = self.g.throw_call(THROW_NPE);
                self.code
                    .extend([I::BrOnNonNull(0), I::Call(npe), I::Unreachable]);
                ValType::Ref(RefType {
                    nullable: false,
                    ..r
                })
            }
            Ty::Val(t) => t,
            Ty::Never => anyref(),
            Ty::Void => panic!("void argument to Objects.requireNonNull"),
        };
        self.code[block] = I::Block(BlockType::Result(result));
        self.close();
        Ty::Val(result)
    }

    fn external_call(
        &mut self,
        kind: InvokeKind,
        mr: &MemberRef,
        receiver: Option<&IrExpr>,
        args: &[IrExpr],
    ) -> Ty {
        if kind == InvokeKind::Static && is_require_non_null(mr) {
            return self.require_non_null(&args[0]);
        }
        let mut ops: Vec<&IrExpr> = receiver.into_iter().collect();
        ops.extend(args.iter());
        match mr.owner.as_str() {
            // a runtime member: the import the front end named
            "$ext" => {
                // In a method that cannot suspend, its thread cannot change under it: its fiber
                // (`const $fiber = ObjectOps.fiber()`, kept for restores and monitor owners) is 0,
                // which the monitors read as the current one, and restores are nothing
                if !self.method_may_suspend() {
                    if mr.name == "static:jvm/object#ObjectOps.fiber()D" {
                        self.code.push(I::F64Const(0f64.into()));
                        return Ty::Val(ValType::F64);
                    }
                    if mr.name == "static:jvm/object#ObjectOps.setFiber(D)V" && args.len() == 1 {
                        let t = self.expr(&args[0]);
                        self.drop_value(t);
                        return Ty::Void;
                    }
                }
                // The current fiber is the shared env.fiber global (G_FIBER). fiber(): the global,
                // or 0 until the thread asks for its first time, when the runtime gives it an id.
                if mr.name == FIBER_KEY && args.is_empty() {
                    return self.current_fiber();
                }
                if mr.name == "static:jvm/object#ObjectOps.setFiber(D)V" && args.len() == 1 {
                    self.value(&args[0], ValType::F64);
                    self.code.push(I::GlobalSet(G_FIBER));
                    return Ty::Void;
                }
                // ObjectOps.useFiber(fiber, value) after a call that may have suspended: the value,
                // then the fiber set again (other threads ran meanwhile)
                if mr.name.starts_with("static:jvm/object#ObjectOps.useFiber(")
                    && args.len() == 2
                    && self.g.expr_may_suspend(&args[1])
                {
                    let t = self.expr(&args[1]);
                    let keep = match t {
                        Ty::Val(v) => {
                            let l = self.new_local(v);
                            self.code.push(I::LocalSet(l));
                            Some((l, v))
                        }
                        _ => None,
                    };
                    self.value(&args[0], ValType::F64);
                    self.code.push(I::GlobalSet(G_FIBER));
                    let (_, ret) = self.g.types.method_sig(None, &mr.descriptor);
                    return match (keep, ret) {
                        (Some((l, v)), Some(rt)) => {
                            self.code.push(I::LocalGet(l));
                            self.coerce(Ty::Val(v), rt);
                            Ty::Val(rt)
                        }
                        (Some((l, v)), None) => {
                            self.code.push(I::LocalGet(l));
                            Ty::Val(v)
                        }
                        (None, _) => t,
                    };
                }
                // ObjectOps.useFiber(fiber, value): the fiber needs setting again only if computing
                // the value may have suspended (other threads ran meanwhile)
                if mr.name.starts_with("static:jvm/object#ObjectOps.useFiber(")
                    && args.len() == 2
                    && !self.g.expr_may_suspend(&args[1])
                {
                    let (_, ret) = self.g.types.method_sig(None, &mr.descriptor);
                    return match ret {
                        Some(rt) => {
                            self.value(&args[1], rt);
                            Ty::Val(rt)
                        }
                        None => {
                            let t = self.expr(&args[1]);
                            self.drop_value(t);
                            Ty::Void
                        }
                    };
                }
                return self.ext_import(kind, &mr.name, &mr.descriptor, receiver, args);
            }
            // `$fiber` (name: the setFiber import's key): a call, then the fiber set again, if the
            // call may suspend
            "$fiber" => {
                let suspends = self.g.expr_may_suspend(&args[1]);
                let t = self.expr(&args[1]);
                if !suspends {
                    return t;
                }
                let keep = match t {
                    Ty::Val(v) => {
                        let l = self.new_local(v);
                        self.code.push(I::LocalSet(l));
                        Some((l, v))
                    }
                    _ => None,
                };
                self.value(&args[0], ValType::F64);
                self.code.push(I::GlobalSet(G_FIBER));
                return match keep {
                    Some((l, v)) => {
                        self.code.push(I::LocalGet(l));
                        Ty::Val(v)
                    }
                    None => t,
                };
            }
            // ObjectOps.trackFinalizer(object, bag, finalizer): the glue registers the object in a
            // FinalizationRegistry with its `$fin` bag, and runs the front end's `$fin.run` on the
            // bag once the object is collected
            "$fintrack" => {
                let any = anyref();
                self.value(&args[0], any);
                self.value(&args[1], any);
                self.value(&args[2], ValType::I32);
                let f = self
                    .g
                    .import_fn("glue", "fin_track", &[any, any, ValType::I32], &[]);
                self.code.push(I::Call(f));
                return Ty::Void;
            }
            "$trap" => return self.unsupported(format!("front end: {}", mr.name), &ops),
            "$arr" => return self.arr_intrinsic(&mr.name, &mr.descriptor, args),
            // SoftReference.ts's weakRefTo / derefWeak: glue imports taking and giving raw anyrefs (the
            // WeakRef holds the module's object itself, not a JS mirror of it)
            "$weak" => {
                let any = anyref();
                self.value(&args[0], any);
                let name = if mr.name == "new" {
                    "weak_new"
                } else {
                    "weak_deref"
                };
                let f = self.g.import_fn("glue", name, &[any], &[any]);
                self.code.push(I::Call(f));
                return Ty::Val(any);
            }
            // Native memory (memory 0): sun.misc.Unsafe's scalar accesses, (unsafe, address,
            // value?) with the Unsafe only checked for null, and the module's runtime classes'
            // (tools/wasm/runtime/$native.ts) loads, stores, copy and allocator
            "$native" => return self.native_memory(&mr.name, args),
            // String.charAt / length as the engine's JS string builtins (strings are JS strings
            // held as anyref: extern.convert_any gives them back as externref)
            "$jsstr" => {
                let ext = ValType::Ref(RefType::EXTERNREF);
                self.value(&args[0], anyref());
                self.code.push(I::ExternConvertAny);
                return match mr.name.as_str() {
                    "charCodeAt" => {
                        self.value(&args[1], ValType::I32);
                        let f = self.g.import_builtin(
                            "wasm:js-string",
                            "charCodeAt",
                            &[ext, ValType::I32],
                            &[ValType::I32],
                        );
                        self.code.push(I::Call(f));
                        Ty::Val(ValType::I32)
                    }
                    "length" => {
                        let f = self.g.import_builtin(
                            "wasm:js-string",
                            "length",
                            &[ext],
                            &[ValType::I32],
                        );
                        self.code.push(I::Call(f));
                        Ty::Val(ValType::I32)
                    }
                    other => panic!("no JS string builtin {other}"),
                };
            }
            "java/lang/Math" => {}
            // System.currentTimeMillis / nanoTime: the glue reads the clock as a number (Date.now,
            // performance.now in ns), made a long here: no BigInt crosses per call
            "java/lang/System" => {
                // System.arraycopy (the front end sends every one here): one array.copy of the
                // arrays' kind (memmove, throws Java's exceptions), no copy across to JS
                if mr.name == "arraycopy"
                    && mr.descriptor == "(Ljava/lang/Object;ILjava/lang/Object;II)V"
                {
                    let f = self.g.helper(Helper::ArrayCopy);
                    self.args_for(
                        args,
                        &[anyref(), ValType::I32, anyref(), ValType::I32, ValType::I32],
                        mr,
                    );
                    self.code.push(I::Call(f));
                    return Ty::Void;
                }
                let name = match (mr.name.as_str(), mr.descriptor.as_str()) {
                    ("currentTimeMillis", "()J") => "millis",
                    ("nanoTime", "()J") => "nanos",
                    _ => {
                        return self.unsupported(
                            format!("JDK call {}.{}{}", mr.owner, mr.name, mr.descriptor),
                            &ops,
                        );
                    }
                };
                let f = self.g.import_fn("glue", name, &[], &[ValType::F64]);
                self.code.push(I::Call(f));
                self.code.push(I::I64TruncSatF64S);
                return Ty::Val(ValType::I64);
            }
            // bit reinterpretations (the front end maps natives such as jaclib's
            // Stream.floatToRawIntBits here): one instruction, no call out
            "java/lang/Float" | "java/lang/Double" => {
                let (arg, ins, ret) = match (mr.name.as_str(), mr.descriptor.as_str()) {
                    ("floatToRawIntBits", "(F)I") => {
                        (ValType::F32, I::I32ReinterpretF32, ValType::I32)
                    }
                    ("intBitsToFloat", "(I)F") => {
                        (ValType::I32, I::F32ReinterpretI32, ValType::F32)
                    }
                    ("doubleToRawLongBits", "(D)J") => {
                        (ValType::F64, I::I64ReinterpretF64, ValType::I64)
                    }
                    ("longBitsToDouble", "(J)D") => {
                        (ValType::I64, I::F64ReinterpretI64, ValType::F64)
                    }
                    _ => {
                        return self.unsupported(
                            format!("JDK call {}.{}{}", mr.owner, mr.name, mr.descriptor),
                            &ops,
                        );
                    }
                };
                self.value(&args[0], arg);
                self.code.push(ins);
                return Ty::Val(ret);
            }
            _ => {
                return self.unsupported(
                    format!("JDK call {}.{}{}", mr.owner, mr.name, mr.descriptor),
                    &ops,
                );
            }
        }
        let f64v = ValType::F64;
        let one = |s: &mut Self, ins: &[I<'static>]| {
            s.value(&args[0], f64v);
            s.code.extend(ins.iter().cloned());
            Ty::Val(f64v)
        };
        match (mr.name.as_str(), mr.descriptor.as_str()) {
            ("sqrt", "(D)D") => one(self, &[I::F64Sqrt]),
            ("abs", "(D)D") => one(self, &[I::F64Abs]),
            ("floor", "(D)D") => one(self, &[I::F64Floor]),
            ("ceil", "(D)D") => one(self, &[I::F64Ceil]),
            ("min", "(DD)D") | ("max", "(DD)D") => {
                // JS Math.min/max: NaN if either is NaN, -0 < +0 (as f64.min/max)
                self.value(&args[0], f64v);
                self.value(&args[1], f64v);
                self.code.push(if mr.name == "min" {
                    I::F64Min
                } else {
                    I::F64Max
                });
                Ty::Val(f64v)
            }
            (name, "(D)D") => {
                let f = self.g.import_fn("Math", name, &[f64v], &[f64v]);
                self.value(&args[0], f64v);
                self.code.push(I::Call(f));
                Ty::Val(f64v)
            }
            (name, "(DD)D") => {
                let f = self.g.import_fn("Math", name, &[f64v, f64v], &[f64v]);
                self.value(&args[0], f64v);
                self.value(&args[1], f64v);
                self.code.push(I::Call(f));
                Ty::Val(f64v)
            }
            (name, "()D") => {
                let f = self.g.import_fn("Math", name, &[], &[f64v]);
                self.code.push(I::Call(f));
                Ty::Val(f64v)
            }
            _ => self.unsupported(format!("Math.{}{}", mr.name, mr.descriptor), &ops),
        }
    }

    /// A call to a runtime member: references cross as anyref (the glue converts them), numbers
    /// and booleans as themselves.
    fn ext_import(
        &mut self,
        kind: InvokeKind,
        key: &str,
        descriptor: &str,
        receiver: Option<&IrExpr>,
        args: &[IrExpr],
    ) -> Ty {
        let Ok(md) = parse_method_descriptor(descriptor) else {
            let mut ops: Vec<&IrExpr> = receiver.into_iter().collect();
            ops.extend(args.iter());
            return self.unsupported(format!("bad descriptor {descriptor} for {key}"), &ops);
        };
        let wasm = |t: &JFieldType| -> ValType {
            match t {
                JFieldType::Base(BaseType::Long) => ValType::I64,
                JFieldType::Base(BaseType::Float) => ValType::F32,
                JFieldType::Base(BaseType::Double) => ValType::F64,
                JFieldType::Base(_) => ValType::I32,
                _ => anyref(),
            }
        };
        let mut params: Vec<ValType> = Vec::new();
        if let Some(r) = receiver.filter(|_| kind != InvokeKind::Static) {
            params.push(anyref());
            // A client method called without waiting for it (`ObjectOps.detach`): the glue starts
            // it, where a null receiver would fail past the caller's catch. Java throws its
            // NullPointerException at the call. Thrown, never a trap: `may_trap` counts no runtime
            // call as one.
            let spawned = self.g.external(key).is_some_and(|e| e.kind == "spawn");
            if spawned && !is_trivially_nonnull(r) {
                let nn = ValType::Ref(RefType {
                    nullable: false,
                    heap_type: abs_heap(AbstractHeapType::Any),
                });
                self.open(
                    I::Block(BlockType::Result(nn)),
                    false,
                    false,
                    Vec::new(),
                    Vec::new(),
                );
                self.value_to(r, anyref(), &|| format!("receiver of {key}"));
                self.code.push(I::BrOnNonNull(0));
                let npe = self.g.throw_call(THROW_NPE);
                self.code.push(I::Call(npe));
                self.code.push(I::Unreachable);
                self.close();
            } else {
                self.value_to(r, anyref(), &|| format!("receiver of {key}"));
            }
        }
        for (i, (a, p)) in args.iter().zip(md.params.iter()).enumerate() {
            let vt = wasm(p);
            params.push(vt);
            self.value_to(a, vt, &|| format!("arg {i} of {key}"));
        }
        let results: Vec<ValType> = match &md.ret {
            ReturnType::Void => Vec::new(),
            ReturnType::Type(t) => vec![wasm(t)],
        };
        let f = self.g.import_fn("std", key, &params, &results);
        self.code.push(I::Call(f));
        match results.first() {
            Some(v) => Ty::Val(*v),
            None => Ty::Void,
        }
    }
}

/// The locals a body assigns (an outlined try body passes them back); `s0` if a nested try sets it.
fn written_keys(body: &[StructuredStmt], s0: Option<LKey>) -> HashSet<LKey> {
    let mut out: HashSet<LKey> = HashSet::new();
    let mut nested_try = false;
    walk(body, &mut |n| match n {
        Node::Stmt(IrStmt::AssignLocal { dst, .. }) => {
            out.insert(LKey::Local(*dst));
        }
        Node::Stmt(IrStmt::AssignTemp { id, .. }) => {
            out.insert(LKey::Temp(*id));
        }
        Node::Stmt(IrStmt::AssignStackReg { reg, .. }) => {
            out.insert(LKey::Stack(*reg));
        }
        Node::Expr(IrExpr::PostIncLocal { var, .. }) => {
            out.insert(LKey::Local(*var));
        }
        _ => {}
    });
    fn has_try(body: &[StructuredStmt]) -> bool {
        body.iter().any(|s| match s {
            StructuredStmt::TryCatch { .. } => true,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => has_try(then_body) || has_try(else_body),
            StructuredStmt::While { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => has_try(body),
            StructuredStmt::Switch { cases, default, .. } => {
                cases.iter().any(|(_, b)| has_try(b)) || has_try(default)
            }
            StructuredStmt::Labeled { body, .. } => has_try(std::slice::from_ref(body.as_ref())),
            _ => false,
        })
    }
    if has_try(body) {
        nested_try = true;
    }
    if let (true, Some(s)) = (nested_try, s0) {
        out.insert(s);
    }
    out
}

/// Whether a body can trap in trap mode: an array access, a field of something other than
/// `this`, a division, a cast to a client class, or a call into client code (which may do any of
/// those). Runtime calls only throw JS exceptions, which a plain try catches.
fn may_trap(prog: &Prog, body: &[StructuredStmt]) -> bool {
    let mut found = false;
    walk(body, &mut |n| {
        if found {
            return;
        }
        found = match n {
            Node::Expr(e) => match e {
                IrExpr::ArrayLoad { .. }
                | IrExpr::ArrayLength(_)
                | IrExpr::MultiANewArray { .. }
                | IrExpr::NewArray { .. } => true,
                IrExpr::GetField { receiver, .. } | IrExpr::PostIncField { receiver, .. } => {
                    !matches!(**receiver, IrExpr::This(_))
                }
                IrExpr::BinOp { op, .. } => {
                    matches!(op, BinOp::IDiv | BinOp::IRem | BinOp::LDiv | BinOp::LRem)
                }
                IrExpr::CheckCast { target, .. } => {
                    !matches!(target, IrType::Ref(c) if !prog.is_object_class(c))
                }
                IrExpr::Invoke { method, .. } => {
                    method.owner != "$ext" && !is_require_non_null(method)
                }
                IrExpr::NewObject { class, .. } => prog.is_object_class(class),
                IrExpr::Alloc(_) => true,
                _ => false,
            },
            Node::Stmt(st) => match st {
                IrStmt::ArrayStore { .. } => true,
                IrStmt::PutField { receiver, .. } => !matches!(receiver, IrExpr::This(_)),
                _ => false,
            },
        };
    });
    found
}

/// Whether every trap a body may raise is one explicit checks cover where it happens: array
/// loads, stores and lengths, field accesses, division. Calls (a callee may trap), allocations,
/// casts and the array helpers trap where no check of this body sees them.
fn traps_only_locally(body: &[StructuredStmt]) -> bool {
    let mut local = true;
    walk(body, &mut |n| {
        if !local {
            return;
        }
        local = match n {
            Node::Expr(e) => match e {
                IrExpr::Invoke { method, .. } => {
                    method.owner == "$ext"
                        || is_require_non_null(method)
                        || (method.owner == "$arr" && matches!(method.name.as_str(), "get" | "set"))
                }
                IrExpr::NewObject { .. }
                | IrExpr::Alloc(_)
                | IrExpr::NewArray { .. }
                | IrExpr::MultiANewArray { .. }
                | IrExpr::CheckCast { .. } => false,
                _ => true,
            },
            Node::Stmt(_) => true,
        };
    });
    local
}

/// Whether a body has a return (which an outlined try body passes to its caller).
fn walk_returns(body: &[StructuredStmt], found: &mut bool) {
    for s in body {
        match s {
            StructuredStmt::Return(_) | StructuredStmt::ReturnBool(_) => *found = true,
            StructuredStmt::If {
                then_body,
                else_body,
                ..
            } => {
                walk_returns(then_body, found);
                walk_returns(else_body, found);
            }
            StructuredStmt::While { body, .. }
            | StructuredStmt::DoWhile { body, .. }
            | StructuredStmt::For { body, .. }
            | StructuredStmt::Loop { body }
            | StructuredStmt::Block(body) => walk_returns(body, found),
            StructuredStmt::Switch { cases, default, .. } => {
                for (_, b) in cases {
                    walk_returns(b, found);
                }
                walk_returns(default, found);
            }
            StructuredStmt::TryCatch { try_body, catches } => {
                walk_returns(try_body, found);
                for c in catches {
                    walk_returns(&c.body, found);
                }
            }
            StructuredStmt::Labeled { body, .. } => {
                walk_returns(std::slice::from_ref(body.as_ref()), found)
            }
            StructuredStmt::Dispatch { .. } => *found = true,
            _ => {}
        }
    }
}

/// The module's own monitors' waits (tools/wasm/runtime/$native.ts): imports that may suspend.
fn native_suspends(method: &MemberRef) -> bool {
    method.owner == "$native"
        && matches!(
            method.name.as_str(),
            "monitor_checkpoint" | "monitor_block" | "monitor_wait"
        )
}

/// Methods that may suspend: they make an awaited runtime call, or call one that does.
fn compute_suspending(prog: &Prog, reach: &Reach, ext_awaits: &HashSet<String>) -> HashSet<MKey> {
    let mut s: HashSet<MKey> = HashSet::new();
    for k in &reach.methods {
        let Some(body) = prog.method(&k.0, &k.1, &k.2).and_then(|m| m.body.as_ref()) else {
            continue;
        };
        let mut direct = false;
        walk(body, &mut |n| {
            if let Node::Expr(IrExpr::Invoke { method, .. }) = n
                && ((method.owner == "$ext" && ext_awaits.contains(&method.name))
                    || native_suspends(method))
            {
                direct = true;
            }
        });
        if direct {
            s.insert(k.clone());
        }
    }
    loop {
        let mut changed = false;
        for (k, calls) in &reach.calls {
            if !s.contains(k) && calls.iter().any(|c| s.contains(c)) {
                s.insert(k.clone());
                changed = true;
            }
        }
        if !changed {
            return s;
        }
    }
}

fn bucket_default(b: TypeBucket) -> ValType {
    match b {
        TypeBucket::Int => ValType::I32,
        TypeBucket::Long => ValType::I64,
        TypeBucket::Float => ValType::F32,
        TypeBucket::Double => ValType::F64,
        TypeBucket::Ref => anyref(),
    }
}

/// The function names for the name section.
pub fn method_name(prog: &Prog, k: &MKey) -> String {
    let cls = prog.class(&k.0);
    let cname = cls
        .and_then(|c| c.mapped.clone())
        .unwrap_or_else(|| k.0.clone());
    let mname = prog
        .method(&k.0, &k.1, &k.2)
        .and_then(|m| m.mapped.clone())
        .unwrap_or_else(|| k.1.clone());
    format!("{cname}.{mname}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prog::reach_all;

    fn with_codegen(test: impl FnOnce(&mut FnGen<'_, '_>)) {
        let prog = Prog::new(&[]);
        let reach = reach_all(&prog);
        let method = Method {
            name: "test".into(),
            descriptor: "()V".into(),
            access: crate::dump::ACC_STATIC,
            mapped: None,
            params: vec![],
            locals: vec![],
            stack_regs: vec![],
            body: None,
            optimized: false,
        };
        let mut g = Gen::new(
            &prog,
            &reach,
            Options {
                explicit_checks: false,
            },
            vec![],
            &[],
        );
        test(&mut FnGen::new(&mut g, "Test", &method, vec![], None));
    }

    #[test]
    fn packed_array_loads_keep_distinct_types_without_extra_checks() {
        with_codegen(|f| {
            let mut types = HashSet::new();
            for (id, elem) in [
                ArrayElemType::Byte,
                ArrayElemType::Boolean,
                ArrayElemType::Short,
                ArrayElemType::Char,
            ]
            .into_iter()
            .enumerate()
            {
                let unsigned = matches!(elem, ArrayElemType::Boolean | ArrayElemType::Char);
                let array = IrExpr::Temp(id as u32, IrType::Array(Box::new(elem.clone())));
                f.code.clear();
                f.expr(&IrExpr::ArrayLoad {
                    elem,
                    array: Box::new(array),
                    index: Box::new(IrExpr::IntConst(0)),
                });
                let at = match f.code.as_slice() {
                    [I::LocalGet(_), I::I32Const(0), I::ArrayGetS(at)] if !unsigned => *at,
                    [I::LocalGet(_), I::I32Const(0), I::ArrayGetU(at)] if unsigned => *at,
                    code => panic!("unexpected packed load: {code:?}"),
                };
                assert!(types.insert(at));
            }
        });
    }

    #[test]
    fn typed_copy_emits_one_overlapping_array_copy() {
        with_codegen(|f| {
            let arr = IrExpr::Temp(0, IrType::Array(Box::new(ArrayElemType::Int)));
            let args = [
                arr.clone(),
                IrExpr::IntConst(1),
                arr,
                IrExpr::IntConst(0),
                IrExpr::IntConst(3),
            ];
            f.arr_intrinsic("copy", "([II[III)V", &args);
            assert!(matches!(f.code.as_slice(), [
                I::LocalGet(0), I::I32Const(1), I::LocalGet(0), I::I32Const(0), I::I32Const(3),
                I::ArrayCopy { array_type_index_dst: dst, array_type_index_src: src }
            ] if dst == src));
        });
    }

    #[test]
    fn require_non_null_keeps_concrete_type_and_throws_on_unused_result() {
        with_codegen(|f| {
            let arr = IrExpr::Temp(0, IrType::Array(Box::new(ArrayElemType::Char)));
            let t = f.require_non_null(&arr);
            assert_eq!(t, Ty::Val(ref_nn(f.g.types.arr(ArrKind::U16))));
            f.drop_value(t);
            let npe = f.g.throw_call(THROW_NPE);
            assert!(matches!(f.code.as_slice(), [
                I::Block(_), I::LocalGet(0), I::BrOnNonNull(0), I::Call(th), I::Unreachable, I::End, I::Drop
            ] if *th == npe));
        });
    }
}
