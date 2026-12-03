//! Dumps a client jar as JSON: classes, fields, methods, each method's instructions (offset,
//! length, opcode, resolved operand) and its local webs exactly as lazarus keys `local` rows.
use lazarus_classfile::{
    ClassFile, ConstantPoolEntry, Instruction, load_archive, parse_method_descriptor,
};
use lazarus_ir::webs::local_webs;
use serde_json::{Value, json};

fn cp_const(cf: &ClassFile, idx: u16) -> Value {
    match cf.constant_pool.get(idx) {
        Some(ConstantPoolEntry::Integer(v)) => json!({"i": v}),
        Some(ConstantPoolEntry::Float(v)) => json!({"f": v.to_string()}),
        Some(ConstantPoolEntry::Long(v)) => json!({"j": v.to_string()}),
        Some(ConstantPoolEntry::Double(v)) => json!({"d": v.to_string()}),
        Some(ConstantPoolEntry::String { string_index }) => {
            json!({"s": cf.constant_pool.utf8(*string_index).unwrap_or("?")})
        }
        Some(ConstantPoolEntry::Class { name_index }) => {
            json!({"c": cf.constant_pool.utf8(*name_index).unwrap_or("?")})
        }
        _ => json!(null),
    }
}

fn op_json(cf: &ClassFile, op: &Instruction) -> (String, Value) {
    let field = |i: u16| match cf.constant_pool.field_ref(i) {
        Ok(r) => json!([r.owner, r.name, r.descriptor]),
        Err(_) => json!(null),
    };
    let method = |i: u16| match cf.constant_pool.method_ref(i) {
        Ok(r) => json!([r.owner, r.name, r.descriptor]),
        Err(_) => json!(null),
    };
    let class = |i: u16| json!(cf.constant_pool.class_name(i).unwrap_or("?"));
    let (name, arg) = match op {
        Instruction::GetStatic(i) => ("GetStatic", field(*i)),
        Instruction::PutStatic(i) => ("PutStatic", field(*i)),
        Instruction::GetField(i) => ("GetField", field(*i)),
        Instruction::PutField(i) => ("PutField", field(*i)),
        Instruction::InvokeVirtual(i) => ("InvokeVirtual", method(*i)),
        Instruction::InvokeSpecial(i) => ("InvokeSpecial", method(*i)),
        Instruction::InvokeStatic(i) => ("InvokeStatic", method(*i)),
        Instruction::InvokeInterface { index, .. } => ("InvokeInterface", method(*index)),
        Instruction::New(i) => ("New", class(*i)),
        Instruction::ANewArray(i) => ("ANewArray", class(*i)),
        Instruction::CheckCast(i) => ("CheckCast", class(*i)),
        Instruction::InstanceOf(i) => ("InstanceOf", class(*i)),
        Instruction::MultiANewArray { index, dimensions } => {
            ("MultiANewArray", json!([class(*index), dimensions]))
        }
        Instruction::Ldc(i) => ("Ldc", cp_const(cf, *i)),
        Instruction::Ldc2W(i) => ("Ldc", cp_const(cf, *i)),
        other => {
            let v = serde_json::to_value(other).unwrap();
            return match v {
                Value::String(s) => (s, Value::Null),
                Value::Object(m) => {
                    let (k, v) = m.into_iter().next().unwrap();
                    (k, v)
                }
                v => ("?".into(), v),
            };
        }
    };
    (name.to_string(), arg)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let archive = load_archive(&args[1]).expect("load jar");
    let mut classes = Vec::new();
    for cf in &archive.classes {
        let fields: Vec<Value> = cf
            .fields
            .iter()
            .map(|f| {
                json!({"name": f.name, "desc": f.descriptor, "access": f.access_flags.0,
                       "static": f.access_flags.is_static()})
            })
            .collect();
        let mut methods = Vec::new();
        for m in &cf.methods {
            let is_static = m.access_flags.is_static();
            let mut entry_slots: Vec<u16> = Vec::new();
            let mut slot: u16 = if is_static { 0 } else { 1 };
            if !is_static {
                entry_slots.push(0);
            }
            if let Ok(md) = parse_method_descriptor(&m.descriptor) {
                for p in &md.params {
                    entry_slots.push(slot);
                    slot += p.slot_size() as u16;
                }
            }
            let (insns, webs) = match &m.code {
                Some(code) => {
                    let insns: Vec<Value> = code
                        .instructions
                        .iter()
                        .map(|ins| {
                            let (name, arg) = op_json(cf, &ins.op);
                            json!([ins.pc, ins.len, name, arg])
                        })
                        .collect();
                    let webs: Vec<Value> = local_webs(code, &entry_slots)
                        .iter()
                        .map(|w| {
                            json!({"slot": w.slot, "start": w.start, "entry": w.is_entry,
                                   "defs": w.defs, "uses": w.uses})
                        })
                        .collect();
                    let handlers: Vec<Value> = code
                        .exception_table
                        .iter()
                        .map(|e| json!([e.start_pc, e.end_pc, e.handler_pc]))
                        .collect();
                    (json!({"code": insns, "handlers": handlers}), json!(webs))
                }
                None => (json!(null), json!([])),
            };
            methods.push(json!({"name": m.name, "desc": m.descriptor, "access": m.access_flags.0,
                "static": is_static, "entry_slots": entry_slots, "body": insns, "webs": webs}));
        }
        classes.push(json!({"name": cf.this_class, "super": cf.super_class,
            "interfaces": cf.interfaces, "access": cf.access_flags.0,
            "fields": fields, "methods": methods}));
    }
    println!("{}", serde_json::to_string(&json!({"classes": classes})).unwrap());
}
