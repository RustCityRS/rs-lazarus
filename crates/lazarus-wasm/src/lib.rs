//! Compiles lazarus IR to a WasmGC module.
//!
//! The IR comes from the TypeScript front end (`std/tools/wasm/frontend.ts`, a whole client:
//! `all`) or from lazarus's `LAZARUS_WASM_DUMP` (the speed test: `roots` classes). Runtime members
//! become imports (module `std`, keyed by the front end), string literals imported globals (module
//! `str`), exceptions JS values thrown with `WebAssembly.JSTag`. The meta JSON beside the module
//! lists the literals, class ids, and the short names its imports and exports go by (the glue's
//! `std/tools/wasm/glue.ts` maps them).
//!
//! Built natively for the `lazarus-wasm` command, and for `wasm32-unknown-unknown` (the `lw_*`
//! exports below) so a decompiled client ships its own compiler (`tools/wasm/backend.ts`).

pub mod codegen;
pub mod dump;
pub mod prog;
pub mod types;

use wasm_encoder::{
    CodeSection, EntityType, ExportKind, ExportSection, FuncType, FunctionSection, GlobalSection,
    GlobalType, ImportSection, MemoryType, Module, NameMap, NameSection, RefType, TagKind, TagType,
    TypeSection, ValType,
};

use codegen::{Gen, GlobalInit, Helper, NATIVE_MEMORY, Options, kind_name, method_name};

/// What to compile: the whole program (`all`) or what `roots` reach; how array accesses check.
pub struct CompileOptions {
    pub all: bool,
    pub roots: Vec<String>,
    pub explicit_checks: bool,
}

/// A compiled module, its meta JSON, and what the compiler reported.
pub struct Output {
    pub wasm: Vec<u8>,
    pub meta: String,
    pub log: Vec<String>,
    /// Set when the module did not validate (`wasm` is still the module, for inspection).
    pub error: Option<String>,
}

/// A short name for the `i`th import or export: letters, then letters and digits.
pub fn short_name(mut i: usize) -> String {
    const FIRST: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    const REST: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let mut s = String::new();
    s.push(FIRST[i % FIRST.len()] as char);
    i /= FIRST.len();
    while i > 0 {
        i -= 1;
        s.push(REST[i % REST.len()] as char);
        i /= REST.len();
    }
    s
}

/// Short names, skipping those taken by the module's fixed exports.
struct Names {
    next: usize,
}

impl Names {
    fn take(&mut self) -> String {
        loop {
            let n = short_name(self.next);
            self.next += 1;
            if n != "init" && n != "memory" {
                return n;
            }
        }
    }
}

/// Compiles the IR JSON. Panics on IR it cannot compile (the native command reports the panic;
/// the wasm build hands its message to the caller).
pub fn compile(text: &str, opts: &CompileOptions) -> Output {
    let mut log: Vec<String> = Vec::new();
    assert!(
        opts.all || !opts.roots.is_empty(),
        "all or at least one root class"
    );

    let mut de = serde_json::Deserializer::from_str(text);
    de.disable_recursion_limit();
    let mut dump: dump::Dump = serde::Deserialize::deserialize(&mut de).expect("parse IR");
    let n_inits = dump.field_inits.len();
    for w in dump.reinsert_field_inits() {
        log.push(format!("warning: {w}"));
    }
    if n_inits > 0 {
        log.push(format!("field initializers put back: {n_inits}"));
    }
    let prog = prog::Prog::new(&dump.classes);
    let reach = if opts.all {
        prog::reach_all(&prog)
    } else {
        prog::reach(&prog, &opts.roots)
    };
    let order = prog::clinit_order(&prog, &reach);
    log.push(format!(
        "reach: {} methods, {} initialized classes, {} vtable slots",
        reach.methods.len(),
        reach.initialized.len(),
        reach.vslots.len()
    ));

    let mut g = Gen::new(
        &prog,
        &reach,
        Options {
            explicit_checks: opts.explicit_checks,
        },
        order,
        &dump.externals,
    );
    g.compile_methods();

    let mut module = Module::new();

    let mut globals = GlobalSection::new();
    for (vt, mutable, init) in &g.globals {
        let init = match init {
            GlobalInit::Const(c) => c.clone(),
            GlobalInit::Vtable(class) => g.vtable_init(class),
        };
        globals.global(
            GlobalType {
                val_type: *vt,
                mutable: *mutable,
                shared: false,
            },
            &init,
        );
    }

    // WebAssembly.JSTag's type, and the engine builtins' (wasm:js-string), outside the rec group
    // so that they match
    let jstag_type = g.types.len();
    let mut extra = vec![FuncType::new([ValType::Ref(RefType::EXTERNREF)], [])];
    let mut import_types: Vec<u32> = Vec::new();
    for imp in &g.imports {
        match &imp.standalone {
            Some((p, r)) => {
                import_types.push(g.types.len() + extra.len() as u32);
                extra.push(FuncType::new(p.iter().copied(), r.iter().copied()));
            }
            None => import_types.push(imp.ty),
        }
    }
    let mut types = TypeSection::new();
    g.types.encode_with(&mut types, &extra);
    module.section(&types);

    // the runtime's members (`std`) and the glue's helpers (`glue`) go by short names; engine
    // builtins and JS globals (Math) by their own
    let mut std_names = Names { next: 0 };
    let mut glue_names = Names { next: 0 };
    let mut import_names: Vec<[String; 3]> = Vec::new();
    let mut imports = ImportSection::new();
    for (imp, ty) in g.imports.iter().zip(&import_types) {
        let short = match imp.module.as_str() {
            "std" => std_names.take(),
            "glue" => glue_names.take(),
            _ => imp.name.clone(),
        };
        imports.import(&imp.module, &short, EntityType::Function(*ty));
        import_names.push([imp.module.clone(), imp.name.clone(), short]);
    }
    for (i, _) in g.literals.iter().enumerate() {
        imports.import(
            "str",
            &i.to_string(),
            EntityType::Global(GlobalType {
                val_type: ValType::Ref(RefType::ANYREF),
                mutable: false,
                shared: false,
            }),
        );
    }
    // the runtime's native memory: memory 0 (codegen's NATIVE_MEMORY), the only imported one
    imports.import(
        "env",
        "native",
        EntityType::Memory(MemoryType {
            minimum: 0,
            maximum: None,
            memory64: false,
            shared: false,
            page_size_log2: None,
        }),
    );
    // the current fiber (codegen's G_FIBER), right after the literals
    imports.import(
        "env",
        "fiber",
        EntityType::Global(GlobalType {
            val_type: ValType::F64,
            mutable: true,
            shared: false,
        }),
    );
    imports.import(
        "env",
        "jstag",
        EntityType::Tag(TagType {
            kind: TagKind::Exception,
            func_type_idx: jstag_type,
        }),
    );
    module.section(&imports);

    let mut functions = FunctionSection::new();
    for t in g.method_types.iter().chain(g.helper_types.iter()) {
        functions.function(*t);
    }
    module.section(&functions);

    module.section(&globals);

    let n_imports = g.imports.len() as u32;
    let n_methods = g.methods.len() as u32;
    let mut exports = ExportSection::new();
    let mut exported: Vec<[String; 2]> = Vec::new();
    let mut export_names = Names { next: 0 };
    if opts.all {
        for want in &dump.exports {
            let Some(p) = want.find('(') else { continue };
            let Some((class, name)) = want[..p].rsplit_once('.') else {
                continue;
            };
            let k = (class.to_owned(), name.to_owned(), want[p..].to_owned());
            if let Some(i) = g.methods.iter().position(|m| *m == k) {
                let short = export_names.take();
                exports.export(&short, ExportKind::Func, n_imports + i as u32);
                exported.push([want.clone(), short]);
            }
        }
    } else {
        // the speed test's driver calls the roots' statics by name
        for (i, k) in g.methods.iter().enumerate() {
            if opts.roots.contains(&k.0)
                && k.1 != "<clinit>"
                && prog.method(&k.0, &k.1, &k.2).is_some_and(|m| m.is_static())
            {
                exports.export(&k.1, ExportKind::Func, n_imports + i as u32);
                exported.push([k.1.clone(), k.1.clone()]);
            }
        }
    }
    for (i, h) in g.helpers.iter().enumerate() {
        if let Some(name) = Gen::helper_export(h) {
            let index = n_imports + n_methods + i as u32;
            exports.export(&name, ExportKind::Func, index);
            // The JNI copy names address the same linear memory as the glue's array transfers.
            match h {
                Helper::ArrToMem(k) => exports.export(
                    &format!("$arrToNative_{}", kind_name(*k)),
                    ExportKind::Func,
                    index,
                ),
                Helper::ArrFromMem(k) => exports.export(
                    &format!("$arrFromNative_{}", kind_name(*k)),
                    ExportKind::Func,
                    index,
                ),
                _ => continue,
            };
        }
    }
    exports.export("memory", ExportKind::Memory, NATIVE_MEMORY);
    module.section(&exports);

    let mut code = CodeSection::new();
    for b in g.method_bodies.iter().chain(g.helper_bodies.iter()) {
        code.function(&g.finish(b));
    }
    module.section(&code);

    // full names for profiles and traps (wasm-opt drops them unless asked to keep them)
    let mut names = NameMap::new();
    let mut fn_names: Vec<String> = Vec::new();
    for (i, imp) in g.imports.iter().enumerate() {
        let n = format!("{}:{}", imp.module, imp.name);
        names.append(i as u32, &n);
        fn_names.push(n);
    }
    for (i, k) in g.methods.iter().enumerate() {
        let n = method_name(&prog, k);
        names.append(n_imports + i as u32, &n);
        fn_names.push(n);
    }
    for (i, h) in g.helpers.iter().enumerate() {
        let n = Gen::helper_name(h);
        names.append(n_imports + n_methods + i as u32, &n);
        fn_names.push(n);
    }
    let mut name_section = NameSection::new();
    name_section.functions(&names);
    module.section(&name_section);

    let wasm = module.finish();
    let mut warnings: Vec<(&String, &usize)> = g.warnings.iter().collect();
    // what traps at run time first: boxing only costs a glue call
    warnings.sort_by(|a, b| {
        let boxing = |w: &str| w.starts_with("boxing");
        boxing(a.0).cmp(&boxing(b.0)).then(b.1.cmp(a.1))
    });
    for (w, n) in &warnings {
        log.push(format!("warning ({n}x): {w}"));
    }

    let meta = serde_json::json!({
        "strings": g.literals,
        "classIds": g.types.class_ids,
        "imports": import_names,
        "exports": exported,
        "tries": g.tries,
    });

    let error = validate(&wasm, &fn_names, n_imports).err();
    log.push(format!(
        "{} bytes, {} functions, {} helpers, {} imports, {} exports, {} literals, checks: {}",
        wasm.len(),
        g.methods.len(),
        g.helpers.len(),
        g.imports.len(),
        exported.len(),
        g.literals.len(),
        if opts.explicit_checks {
            "explicit"
        } else {
            "trap"
        }
    ));
    Output {
        wasm,
        meta: serde_json::to_string(&meta).unwrap(),
        log,
        error,
    }
}

/// Validates the module; on failure names the function holding the bad offset.
fn validate(bytes: &[u8], names: &[String], n_imports: u32) -> Result<(), String> {
    let mut v = wasmparser::Validator::new_with_features(wasmparser::WasmFeatures::all());
    let Err(e) = v.validate_all(bytes) else {
        return Ok(());
    };
    let off = e.offset();
    let mut func = n_imports as usize;
    for payload in wasmparser::Parser::new(0).parse_all(bytes) {
        if let Ok(wasmparser::Payload::CodeSectionEntry(body)) = payload {
            let r = body.range();
            if r.contains(&off) {
                return Err(format!(
                    "{e} in function {func} {}",
                    names.get(func).map(String::as_str).unwrap_or("?")
                ));
            }
            func += 1;
        }
    }
    Err(e.to_string())
}

/// The compiler as a wasm32 module, for `tools/wasm/backend.ts`: the caller writes the IR into
/// memory from `lw_alloc`, calls `lw_compile`, and reads each output by `lw_out_ptr`/`lw_out_len`
/// (0: module, 1: meta JSON, 2: log, 3: error or panic message).
#[cfg(target_arch = "wasm32")]
mod wasm_api {
    use std::cell::RefCell;

    thread_local! {
        static OUT: RefCell<[Vec<u8>; 4]> = RefCell::new(Default::default());
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn lw_alloc(n: usize) -> *mut u8 {
        let mut v = Vec::<u8>::with_capacity(n);
        let p = v.as_mut_ptr();
        std::mem::forget(v);
        p
    }

    /// Compiles the IR at `ptr` (`len` bytes, UTF-8 JSON, taken back by the compiler). `flags`
    /// bit 0: explicit checks. 0 when the module validated.
    #[unsafe(no_mangle)]
    pub extern "C" fn lw_compile(ptr: *mut u8, len: usize, flags: u32) -> u32 {
        std::panic::set_hook(Box::new(|info| {
            let msg = info.to_string();
            OUT.with(|o| o.borrow_mut()[3] = msg.into_bytes());
        }));
        let bytes = unsafe { Vec::from_raw_parts(ptr, len, len) };
        let text = String::from_utf8(bytes).expect("IR is UTF-8");
        let opts = super::CompileOptions {
            all: true,
            roots: Vec::new(),
            explicit_checks: flags & 1 != 0,
        };
        let out = super::compile(&text, &opts);
        drop(text);
        let failed = out.error.is_some();
        OUT.with(|o| {
            let mut o = o.borrow_mut();
            o[0] = out.wasm;
            o[1] = out.meta.into_bytes();
            o[2] = out.log.join("\n").into_bytes();
            o[3] = out.error.unwrap_or_default().into_bytes();
        });
        u32::from(failed)
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn lw_out_ptr(which: usize) -> *const u8 {
        OUT.with(|o| o.borrow()[which].as_ptr())
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn lw_out_len(which: usize) -> usize {
        OUT.with(|o| o.borrow()[which].len())
    }
}
