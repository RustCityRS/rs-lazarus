//! `LAZARUS_WASM_DUMP=<file>`: writes every class's fields and every method's final structured IR
//! as JSON, for the experimental WasmGC backend (`crates/lazarus-wasm`) to compile.
//!
//! A method that went through the TypeScript optimizations (field hoisting, array-loop rewrites,
//! shared array reads) is dumped as optimized; the rest (folded constructors, inlined wrappers,
//! static initializers moved into declarations) are structured again without them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use lazarus_cfg::StructuredStmt;
use lazarus_classfile::ClassFile;
use lazarus_ir::{ClassHierarchy, IrExpr, IrMethod};
use lazarus_mapping::NameResolver;
use serde_json::{Value, json};

type MethodKey = (String, String, String);

fn dump_path() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("LAZARUS_WASM_DUMP").map(PathBuf::from))
        .as_ref()
}

fn bodies() -> &'static Mutex<HashMap<MethodKey, Vec<StructuredStmt>>> {
    static BODIES: OnceLock<Mutex<HashMap<MethodKey, Vec<StructuredStmt>>>> = OnceLock::new();
    BODIES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Keeps a method's body as the TypeScript emitter is about to print it.
pub(crate) fn record_body(class: &str, name: &str, descriptor: &str, body: &[StructuredStmt]) {
    if dump_path().is_none() {
        return;
    }
    bodies().lock().unwrap().insert(
        (class.to_owned(), name.to_owned(), descriptor.to_owned()),
        body.to_vec(),
    );
}

/// `field_inits` are the pure initializers lazarus moved out of `<clinit>` and `<init>` onto the
/// field declarations (`hoist_field_initializers`); the dumped method bodies no longer have them.
pub(crate) fn write(
    classes: &[ClassFile],
    lifted_by_class: &[Vec<IrMethod>],
    resolver: &NameResolver,
    hierarchy: &ClassHierarchy,
    field_inits: &HashMap<(String, String, String), IrExpr>,
) -> std::io::Result<()> {
    let Some(path) = dump_path() else {
        return Ok(());
    };
    let recorded = bodies().lock().unwrap();
    let mut out_classes = Vec::with_capacity(classes.len());
    for (cf, irs) in classes.iter().zip(lifted_by_class) {
        let rc = resolver.classes.get(&cf.this_class);
        let fields: Vec<Value> = cf
            .fields
            .iter()
            .map(|f| {
                let key = (cf.this_class.clone(), f.name.clone(), f.descriptor.clone());
                json!({
                    "name": f.name,
                    "descriptor": f.descriptor,
                    "access": f.access_flags.0,
                    "constant": f.constant_value,
                    "mapped": resolver.fields.get(&key).map(|r| r.ts_name.clone()),
                })
            })
            .collect();
        let methods: Vec<Value> = cf
            .methods
            .iter()
            .zip(irs)
            .map(|(m, ir)| {
                let key = (cf.this_class.clone(), m.name.clone(), m.descriptor.clone());
                let (body, optimized) = if m.code.is_none() {
                    (None, false)
                } else if let Some(b) = recorded.get(&key) {
                    (Some(b.clone()), true)
                } else {
                    (
                        Some(lazarus_cfg::structure_method_with_options(
                            ir,
                            None,
                            Some(hierarchy),
                        )),
                        false,
                    )
                };
                json!({
                    "name": m.name,
                    "descriptor": m.descriptor,
                    "access": m.access_flags.0,
                    "mapped": resolver.methods.get(&key).map(|r| r.ts_name.clone()),
                    "params": ir.params,
                    "locals": ir.locals.iter().collect::<Vec<_>>(),
                    "stack_regs": ir.stack_regs.iter().collect::<Vec<_>>(),
                    "body": body,
                    "optimized": optimized,
                })
            })
            .collect();
        out_classes.push(json!({
            "name": cf.this_class,
            "mapped": rc.map(|r| r.mapped_path.clone()),
            "super": cf.super_class,
            "interfaces": cf.interfaces,
            "access": cf.access_flags.0,
            "fields": fields,
            "methods": methods,
        }));
    }
    let mut inits: Vec<(&(String, String, String), &IrExpr)> = field_inits.iter().collect();
    inits.sort_by(|a, b| a.0.cmp(b.0));
    let inits: Vec<Value> = inits
        .into_iter()
        .map(|((owner, name, desc), expr)| json!([owner, name, desc, expr]))
        .collect();
    let file = std::fs::File::create(path)?;
    serde_json::to_writer(
        std::io::BufWriter::new(file),
        &json!({ "classes": out_classes, "field_inits": inits }),
    )?;
    eprintln!(
        "wasm dump: wrote {} classes to {}",
        classes.len(),
        path.display()
    );
    Ok(())
}
